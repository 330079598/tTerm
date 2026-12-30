//! Minimal HTTP/1.1 request parsing and loopback security checks.
//!
//! The parser is generic over `AsyncRead` so a later TLS wrapper can reuse it
//! without changing the framing or validation rules. It accepts one request per
//! connection because every response is sent with `Connection: close`.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};
use tterm_core::mcp::remote_token::constant_time_token_eq;

use crate::protocol::MAX_LINE_BYTES;

/// Largest accepted request head, including the request line and headers.
pub(crate) const MAX_HEADER_BYTES: usize = 16 * 1024;
/// Largest accepted request body in bytes.
pub(crate) const MAX_BODY_BYTES: usize = MAX_LINE_BYTES;
/// How long the request line and headers may take to arrive.
const HEADER_TIMEOUT: Duration = Duration::from_secs(15);
/// How long the request body may take to arrive after the headers.
const BODY_TIMEOUT: Duration = Duration::from_secs(15);
/// Extra framing bytes allowed on top of the body limit for chunked requests.
const CHUNK_OVERHEAD_BYTES: usize = 64 * 1024;

/// One decoded HTTP request.
#[derive(Debug)]
pub(crate) struct HttpRequest {
    /// The request method, such as `POST`.
    pub method: String,
    /// The request path without its query string.
    pub path: String,
    /// Lower-case header names paired with trimmed values.
    pub headers: Vec<(String, String)>,
    /// The decoded request body.
    pub body: Vec<u8>,
}

impl HttpRequest {
    /// Returns the first header matching `name`, ignoring ASCII case.
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// An HTTP rejection produced before or during request validation.
#[derive(Debug)]
pub(crate) struct HttpFailure {
    /// The HTTP status code to send.
    pub status: u16,
    /// Extra response headers such as `Allow` or `WWW-Authenticate`.
    pub headers: Vec<(String, String)>,
}

impl HttpFailure {
    fn new(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
        }
    }

    fn with_header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }
}

/// The Host header authority permitted for a listener.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AllowedHost {
    /// Loopback HTTP accepts only `127.0.0.1`, `localhost` and `[::1]`.
    Loopback,
    /// Direct LAN HTTPS accepts only the address it is bound to, plus
    /// `localhost` when bound to a loopback address.
    LanBind(IpAddr),
}

/// Reads one HTTP/1.1 request from `stream`.
pub(crate) async fn read_request<R: AsyncRead + Unpin>(
    stream: &mut R,
) -> Result<HttpRequest, HttpFailure> {
    let mut reader = BufReader::new(stream);
    let (method, target, version, headers) =
        tokio::time::timeout(HEADER_TIMEOUT, read_head(&mut reader))
            .await
            .map_err(|_| HttpFailure::new(408))??;
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return Err(HttpFailure::new(400));
    }
    let path = target
        .split('?')
        .next()
        .unwrap_or(target.as_str())
        .to_string();
    let body = tokio::time::timeout(BODY_TIMEOUT, read_body(&mut reader, &headers))
        .await
        .map_err(|_| HttpFailure::new(408))??;
    Ok(HttpRequest {
        method,
        path,
        headers,
        body,
    })
}

/// Validates the method, path, Host, Origin and bearer token of a request.
pub(crate) fn validate_request(
    request: &HttpRequest,
    bearer_token: &str,
    allowed_host: AllowedHost,
) -> Result<(), HttpFailure> {
    if request.method != "POST" && request.method != "DELETE" {
        return Err(HttpFailure::new(405).with_header("Allow", "POST"));
    }
    if request.path != "/mcp" && request.path != "/" {
        return Err(HttpFailure::new(404));
    }
    if let Some(origin) = request.header("origin")
        && !origin.trim().is_empty()
    {
        return Err(HttpFailure::new(403));
    }
    check_host(request, allowed_host)?;
    check_authorization(request, bearer_token)
}

fn check_host(request: &HttpRequest, allowed_host: AllowedHost) -> Result<(), HttpFailure> {
    let host = request
        .header("host")
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| HttpFailure::new(403))?;
    if host_allowed(host, allowed_host) {
        Ok(())
    } else {
        Err(HttpFailure::new(403))
    }
}

fn host_allowed(host: &str, allowed_host: AllowedHost) -> bool {
    match allowed_host {
        AllowedHost::Loopback => loopback_host_allowed(host),
        AllowedHost::LanBind(bind_ip) => lan_host_allowed(host, bind_ip),
    }
}

fn loopback_host_allowed(host: &str) -> bool {
    if host.starts_with('[') {
        let Some(close) = host.find(']') else {
            return false;
        };
        if !host[..=close].eq_ignore_ascii_case("[::1]") {
            return false;
        }
        let rest = &host[close + 1..];
        return rest.is_empty() || rest.strip_prefix(':').is_some_and(valid_port);
    }
    unbracketed_host_allowed(host, |name| {
        name.eq_ignore_ascii_case("127.0.0.1") || name.eq_ignore_ascii_case("localhost")
    })
}

fn lan_host_allowed(host: &str, bind_ip: IpAddr) -> bool {
    match bind_ip {
        IpAddr::V4(ip) => unbracketed_host_allowed(host, |name| {
            name.parse::<Ipv4Addr>().ok() == Some(ip)
                || (ip.is_loopback() && name.eq_ignore_ascii_case("localhost"))
        }),
        IpAddr::V6(ip) => {
            if let Some((parsed, rest)) = bracketed_ipv6(host) {
                return parsed == ip
                    && (rest.is_empty() || rest.strip_prefix(':').is_some_and(valid_port));
            }
            ip.is_loopback()
                && unbracketed_host_allowed(host, |name| name.eq_ignore_ascii_case("localhost"))
        }
    }
}

fn bracketed_ipv6(host: &str) -> Option<(Ipv6Addr, &str)> {
    let inner = host.strip_prefix('[')?;
    let close = inner.find(']')?;
    let parsed = inner[..close].parse::<Ipv6Addr>().ok()?;
    Some((parsed, &inner[close + 1..]))
}

fn unbracketed_host_allowed(host: &str, matches_name: impl Fn(&str) -> bool) -> bool {
    let (name, port) = match host.rfind(':') {
        Some(index) => (&host[..index], Some(&host[index + 1..])),
        None => (host, None),
    };
    if let Some(port) = port
        && !valid_port(port)
    {
        return false;
    }
    matches_name(name)
}

fn valid_port(port: &str) -> bool {
    !port.is_empty()
        && port.len() <= 5
        && port.bytes().all(|byte| byte.is_ascii_digit())
        && port.parse::<u16>().is_ok()
}

fn check_authorization(request: &HttpRequest, bearer_token: &str) -> Result<(), HttpFailure> {
    let unauthorized = || HttpFailure::new(401).with_header("WWW-Authenticate", "Bearer");
    let header = request
        .header("authorization")
        .map(str::trim)
        .ok_or_else(unauthorized)?;
    let split = header
        .find(|character: char| character.is_ascii_whitespace())
        .ok_or_else(unauthorized)?;
    if !header[..split].eq_ignore_ascii_case("bearer") {
        return Err(unauthorized());
    }
    let token = header[split..].trim();
    if token.is_empty() || !constant_time_token_eq(bearer_token, token) {
        return Err(unauthorized());
    }
    Ok(())
}

async fn read_head<R: AsyncBufRead + Unpin>(
    reader: &mut R,
) -> Result<(String, String, String, Vec<(String, String)>), HttpFailure> {
    let mut budget = MAX_HEADER_BYTES;
    let request_line = read_line_budget(reader, &mut budget)
        .await?
        .ok_or_else(|| HttpFailure::new(400))?;
    let request_line = String::from_utf8(request_line).map_err(|_| HttpFailure::new(400))?;
    let mut parts = request_line.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| HttpFailure::new(400))?
        .to_string();
    let target = parts
        .next()
        .ok_or_else(|| HttpFailure::new(400))?
        .to_string();
    let version = parts
        .next()
        .ok_or_else(|| HttpFailure::new(400))?
        .to_string();
    if parts.next().is_some() {
        return Err(HttpFailure::new(400));
    }
    let mut headers = Vec::new();
    loop {
        let line = read_line_budget(reader, &mut budget)
            .await?
            .ok_or_else(|| HttpFailure::new(400))?;
        if line.is_empty() {
            break;
        }
        let text = String::from_utf8(line).map_err(|_| HttpFailure::new(400))?;
        let (name, value) = text.split_once(':').ok_or_else(|| HttpFailure::new(400))?;
        let name = name.trim();
        if name.is_empty() {
            return Err(HttpFailure::new(400));
        }
        headers.push((name.to_ascii_lowercase(), value.trim().to_string()));
    }
    Ok((method, target, version, headers))
}

async fn read_line_budget<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    budget: &mut usize,
) -> Result<Option<Vec<u8>>, HttpFailure> {
    let mut line = Vec::new();
    loop {
        let available = reader.fill_buf().await.map_err(|_| HttpFailure::new(400))?;
        if available.is_empty() {
            if line.is_empty() {
                return Ok(None);
            }
            return Err(HttpFailure::new(400));
        }
        if let Some(position) = available.iter().position(|&byte| byte == b'\n') {
            let take = position + 1;
            if take > *budget {
                return Err(HttpFailure::new(431));
            }
            *budget -= take;
            line.extend_from_slice(&available[..position]);
            reader.consume(take);
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            return Ok(Some(line));
        }
        let length = available.len();
        if length > *budget {
            return Err(HttpFailure::new(431));
        }
        *budget -= length;
        line.extend_from_slice(available);
        reader.consume(length);
    }
}

fn header_value<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

async fn read_body<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    headers: &[(String, String)],
) -> Result<Vec<u8>, HttpFailure> {
    if let Some(encoding) = header_value(headers, "transfer-encoding") {
        if encoding
            .split(',')
            .any(|part| part.trim().eq_ignore_ascii_case("chunked"))
        {
            return read_chunked(reader).await;
        }
        return Err(HttpFailure::new(400));
    }
    let Some(raw_length) = header_value(headers, "content-length") else {
        return Ok(Vec::new());
    };
    let length: usize = raw_length
        .trim()
        .parse()
        .map_err(|_| HttpFailure::new(400))?;
    if length > MAX_BODY_BYTES {
        return Err(HttpFailure::new(413));
    }
    let mut body = vec![0u8; length];
    reader
        .read_exact(&mut body)
        .await
        .map_err(|_| HttpFailure::new(400))?;
    Ok(body)
}

async fn read_chunked<R: AsyncBufRead + Unpin>(reader: &mut R) -> Result<Vec<u8>, HttpFailure> {
    let mut body = Vec::new();
    let mut budget = MAX_BODY_BYTES + CHUNK_OVERHEAD_BYTES;
    loop {
        let line = read_line_budget(reader, &mut budget)
            .await
            .map_err(chunk_line_error)?
            .ok_or_else(|| HttpFailure::new(400))?;
        let line = String::from_utf8(line).map_err(|_| HttpFailure::new(400))?;
        let size_text = line.split(';').next().unwrap_or("").trim();
        if size_text.is_empty() {
            return Err(HttpFailure::new(400));
        }
        let size = usize::from_str_radix(size_text, 16).map_err(|_| HttpFailure::new(400))?;
        if size == 0 {
            loop {
                let trailer = read_line_budget(reader, &mut budget)
                    .await
                    .map_err(chunk_line_error)?
                    .ok_or_else(|| HttpFailure::new(400))?;
                if trailer.is_empty() {
                    return Ok(body);
                }
            }
        }
        if size > MAX_BODY_BYTES.saturating_sub(body.len()) || size > budget {
            return Err(HttpFailure::new(413));
        }
        budget -= size;
        let start = body.len();
        body.resize(start + size, 0);
        reader
            .read_exact(&mut body[start..])
            .await
            .map_err(|_| HttpFailure::new(400))?;
        let separator = read_line_budget(reader, &mut budget)
            .await
            .map_err(chunk_line_error)?
            .ok_or_else(|| HttpFailure::new(400))?;
        if !separator.is_empty() {
            return Err(HttpFailure::new(400));
        }
    }
}

fn chunk_line_error(failure: HttpFailure) -> HttpFailure {
    if failure.status == 431 {
        HttpFailure::new(413)
    } else {
        failure
    }
}
