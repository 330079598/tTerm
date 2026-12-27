//! Exporting session logs and searching their contents.
//!
//! Asciicast export turns the raw log into a recording a player can open,
//! optionally clipped to a time window, themed, idle-collapsed or redacted.
//! Plain-text export streams every part without the viewer's size limit, the
//! preview keeps only the tail of an oversized log, and content search scans
//! the log body while skipping the repeated part headers.

use regex::Regex;
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::ops::ControlFlow;
use std::path::Path;
use std::sync::LazyLock;

use super::{
    DEFAULT_SIZE, Frame, Kind, MAX_TEXT_BYTES, files_of, files_of_kind, group_sessions, open_log,
    read_frames, read_metadata, walk,
};

/// Tail of an oversized log shown in the text viewer, in bytes.
const TAIL_PREVIEW_BYTES: usize = 4 * 1024 * 1024;

/// Terminal colours written to an asciicast header's `theme` field.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AsciicastTheme {
    /// Foreground colour, any CSS colour string.
    pub fg: String,
    /// Background colour, any CSS colour string.
    pub bg: String,
    /// Optional palette entries, written joined by `:`.
    pub palette: Vec<String>,
}

/// Options for writing a session's raw log as an asciicast v2 recording.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AsciicastExportOptions {
    /// Collapse longer pauses when the recording is played back, in seconds.
    pub idle_time_limit: Option<f64>,
    /// Colours the recording should be played with.
    pub theme: Option<AsciicastTheme>,
    /// Earliest event time to include, in microseconds.
    pub start_us: Option<u64>,
    /// Latest event time to include, in microseconds.
    pub end_us: Option<u64>,
    /// Replace credentials in the output with `[REDACTED]`.
    pub redact_secrets: bool,
}

/// Writes a session's raw log as an asciicast v2 recording with `options`.
pub fn export_asciicast_with_options(
    directory: &Path,
    id: &str,
    target: &Path,
    options: &AsciicastExportOptions,
) -> Result<(), String> {
    validate_range(options)?;
    let files = files_of(directory, id)?;
    let metadata = files
        .iter()
        .find_map(|file| read_metadata(&file.path))
        .unwrap_or_default();
    let raw_files = files_of_kind(files, Kind::Raw);
    if raw_files.is_empty() {
        return Err("This session has no raw log to export".to_string());
    }

    let (width, height) = initial_size(&raw_files, options.start_us)?;
    let header = build_header(&metadata, width, height, options);

    let file = File::create(target)
        .map_err(|err| format!("Failed to create '{}': {err}", target.display()))?;
    let mut out = BufWriter::new(file);
    let write_err = |err: std::io::Error| format!("Failed to write '{}': {err}", target.display());
    writeln!(out, "{header}").map_err(write_err)?;

    let start = options.start_us.unwrap_or(0);
    let end = options.end_us;
    let mut text = Utf8Stream::default();
    let mut last_at = 0u64;
    let mut first_resize_skipped = false;
    read_frames(&raw_files, |frame| {
        match frame {
            Frame::Output { at_us, data } => {
                if options.start_us.is_some_and(|start| at_us < start) {
                    return Ok(ControlFlow::Continue(()));
                }
                if end.is_some_and(|end| at_us > end) {
                    return Ok(ControlFlow::Break(()));
                }
                last_at = at_us;
                let chunk = text.push(&data);
                if chunk.is_empty() {
                    return Ok(ControlFlow::Continue(()));
                }
                let chunk = if options.redact_secrets {
                    redact_secrets(&chunk)
                } else {
                    chunk
                };
                let event = serde_json::json!([seconds(at_us.saturating_sub(start)), "o", chunk]);
                writeln!(out, "{event}").map_err(write_err)?;
            }
            Frame::Resize { at_us, cols, rows } => {
                if end.is_some_and(|end| at_us > end) {
                    return Ok(ControlFlow::Break(()));
                }
                if options.start_us.is_some() {
                    // The header already carries the latest size at the start.
                    if at_us <= start {
                        return Ok(ControlFlow::Continue(()));
                    }
                } else if !first_resize_skipped {
                    // The header already has the recording's first size.
                    first_resize_skipped = true;
                    return Ok(ControlFlow::Continue(()));
                }
                let event = serde_json::json!([
                    seconds(at_us.saturating_sub(start)),
                    "r",
                    format!("{cols}x{rows}")
                ]);
                writeln!(out, "{event}").map_err(write_err)?;
            }
        }
        Ok(ControlFlow::Continue(()))
    })?;
    let rest = text.finish();
    if !rest.is_empty() {
        let rest = if options.redact_secrets {
            redact_secrets(&rest)
        } else {
            rest
        };
        let event = serde_json::json!([seconds(last_at.saturating_sub(start)), "o", rest]);
        writeln!(out, "{event}").map_err(write_err)?;
    }
    out.flush().map_err(write_err)
}

fn validate_range(options: &AsciicastExportOptions) -> Result<(), String> {
    if let (Some(start), Some(end)) = (options.start_us, options.end_us)
        && end < start
    {
        return Err("Invalid export time range".to_string());
    }
    Ok(())
}

/// The size the header declares: the first resize normally, or for a clipped
/// export the latest size at the start, falling back to the first one.
fn initial_size(files: &[super::LogFile], start_us: Option<u64>) -> Result<(u16, u16), String> {
    let mut first = None;
    let mut at_start = None;
    read_frames(files, |frame| {
        if let Frame::Resize { at_us, cols, rows } = frame {
            if first.is_none() {
                first = Some((cols, rows));
            }
            if start_us.is_some_and(|start| at_us <= start) {
                at_start = Some((cols, rows));
            }
            if start_us.is_none() {
                return Ok(ControlFlow::Break(()));
            }
        }
        Ok(ControlFlow::Continue(()))
    })?;
    Ok(match start_us {
        None => first.unwrap_or(DEFAULT_SIZE),
        Some(_) => at_start.or(first).unwrap_or(DEFAULT_SIZE),
    })
}

fn build_header(
    metadata: &super::LogMetadata,
    width: u16,
    height: u16,
    options: &AsciicastExportOptions,
) -> serde_json::Value {
    let title = match (metadata.profile.as_str(), metadata.host.as_str()) {
        _ if metadata.session_type != "ssh" => String::new(),
        ("", host) => host.to_string(),
        (profile, host) if host.is_empty() || profile == host => profile.to_string(),
        (profile, host) => format!("{profile} ({host})"),
    };
    let mut header = serde_json::json!({
        "version": 2,
        "width": width,
        "height": height,
        "env": { "TERM": "xterm-256color" },
    });
    if metadata.started_at_ms > 0 {
        header["timestamp"] = (metadata.started_at_ms / 1000).into();
    }
    if !title.is_empty() {
        header["title"] = title.into();
    }
    if let Some(limit) = options.idle_time_limit
        && limit.is_finite()
        && limit > 0.0
    {
        header["idle_time_limit"] = serde_json::json!(limit);
    }
    if let Some(theme) = &options.theme
        && !theme.fg.is_empty()
        && !theme.bg.is_empty()
    {
        let mut value = serde_json::Map::new();
        value.insert("fg".to_string(), theme.fg.clone().into());
        value.insert("bg".to_string(), theme.bg.clone().into());
        if !theme.palette.is_empty() {
            value.insert("palette".to_string(), theme.palette.join(":").into());
        }
        header["theme"] = value.into();
    }
    header
}

/// Turns output bytes into text as they arrive, keeping a character split
/// between two chunks whole.
#[derive(Default)]
struct Utf8Stream {
    pending: Vec<u8>,
}

impl Utf8Stream {
    fn push(&mut self, data: &[u8]) -> String {
        self.pending.extend_from_slice(data);
        let mut text = String::new();
        let mut start = 0;
        loop {
            match std::str::from_utf8(&self.pending[start..]) {
                Ok(valid) => {
                    text.push_str(valid);
                    start = self.pending.len();
                    break;
                }
                Err(error) => {
                    let valid_end = start + error.valid_up_to();
                    if let Ok(prefix) = std::str::from_utf8(&self.pending[start..valid_end]) {
                        text.push_str(prefix);
                    }
                    match error.error_len() {
                        Some(len) => {
                            text.push(char::REPLACEMENT_CHARACTER);
                            start = valid_end + len;
                        }
                        None => {
                            start = valid_end;
                            break;
                        }
                    }
                }
            }
        }
        self.pending.drain(..start);
        text
    }

    fn finish(&mut self) -> String {
        let text = String::from_utf8_lossy(&self.pending).into_owned();
        self.pending.clear();
        text
    }
}

fn seconds(at_us: u64) -> f64 {
    at_us as f64 / 1_000_000.0
}

/// Writes every plain-text part of a session into one file, without the
/// viewer's size limit and without repeating the part headers.
pub fn export_text(directory: &Path, id: &str, target: &Path) -> Result<(), String> {
    let files = files_of_kind(files_of(directory, id)?, Kind::Plain);
    if files.is_empty() {
        return Err("This session has no plain-text log".to_string());
    }
    let file = File::create(target)
        .map_err(|err| format!("Failed to create '{}': {err}", target.display()))?;
    let mut out = BufWriter::new(file);
    for (index, file) in files.iter().enumerate() {
        let mut reader = BufReader::new(open_log(&file.path)?);
        if index > 0 {
            skip_plain_header(&mut reader, &file.path)?;
        }
        std::io::copy(&mut reader, &mut out).map_err(|err| {
            format!(
                "Failed to export terminal log '{}' to '{}': {err}",
                file.path.display(),
                target.display()
            )
        })?;
    }
    out.flush()
        .map_err(|err| format!("Failed to write '{}': {err}", target.display()))
}

/// A session's plain text as the viewer shows it, with the tail of large
/// logs instead of the whole file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextPreview {
    /// The bytes to display.
    pub text: Vec<u8>,
    /// Whether older bytes before the tail were dropped.
    pub truncated: bool,
    /// The full size of the plain-text content, in bytes.
    pub total_bytes: u64,
}

/// Reads a session's plain text, keeping the whole log when it fits and only
/// the tail when it does not.
pub fn load_text_preview(directory: &Path, id: &str) -> Result<TextPreview, String> {
    load_text_preview_with_limits(directory, id, MAX_TEXT_BYTES, TAIL_PREVIEW_BYTES)
}

/// The preview reader with explicit limits, so tests need not write huge logs.
pub(super) fn load_text_preview_with_limits(
    directory: &Path,
    id: &str,
    inline_limit: u64,
    tail_limit: usize,
) -> Result<TextPreview, String> {
    let files = files_of_kind(files_of(directory, id)?, Kind::Plain);
    if files.is_empty() {
        return Err("This session has no plain-text log".to_string());
    }
    let mut text = Vec::new();
    let mut tail = Vec::new();
    let mut truncated = false;
    let mut total_bytes = 0u64;
    for (index, file) in files.iter().enumerate() {
        let mut reader = BufReader::new(open_log(&file.path)?);
        if index > 0 {
            skip_plain_header(&mut reader, &file.path)?;
        }
        let mut chunk = [0u8; 32 * 1024];
        loop {
            let read = reader.read(&mut chunk).map_err(|err| {
                format!(
                    "Failed to read terminal log '{}': {err}",
                    file.path.display()
                )
            })?;
            if read == 0 {
                break;
            }
            let data = &chunk[..read];
            total_bytes = total_bytes.saturating_add(read as u64);
            if truncated {
                append_tail(&mut tail, data, tail_limit);
            } else {
                text.extend_from_slice(data);
                if text.len() as u64 > inline_limit {
                    truncated = true;
                    let start = text.len().saturating_sub(tail_limit);
                    tail = text[start..].to_vec();
                    text = Vec::new();
                }
            }
        }
    }
    if !truncated {
        return Ok(TextPreview {
            text,
            truncated: false,
            total_bytes,
        });
    }
    Ok(TextPreview {
        text: trim_tail_prefix(&tail),
        truncated: true,
        total_bytes,
    })
}

fn append_tail(tail: &mut Vec<u8>, data: &[u8], limit: usize) {
    if limit == 0 {
        tail.clear();
        return;
    }
    if data.len() >= limit {
        tail.clear();
        tail.extend_from_slice(&data[data.len() - limit..]);
        return;
    }
    let overflow = (tail.len() + data.len()).saturating_sub(limit);
    if overflow > 0 {
        tail.drain(..overflow);
    }
    tail.extend_from_slice(data);
}

/// Drops the partial first line, and any split UTF-8 character, from a tail.
fn trim_tail_prefix(tail: &[u8]) -> Vec<u8> {
    if let Some(position) = tail.iter().position(|&byte| byte == b'\n') {
        return tail[position + 1..].to_vec();
    }
    let mut start = 0;
    while start < tail.len() && (tail[start] & 0b1100_0000) == 0b1000_0000 {
        start += 1;
    }
    tail[start..].to_vec()
}

fn skip_plain_header(reader: &mut impl BufRead, path: &Path) -> Result<(), String> {
    let mut skipped = String::new();
    for _ in 0..2 {
        skipped.clear();
        reader
            .read_line(&mut skipped)
            .map_err(|err| format!("Failed to read terminal log '{}': {err}", path.display()))?;
    }
    Ok(())
}

/// Finds sessions whose plain-text body contains `query`, newest first.
pub fn search_content(directory: &Path, query: &str) -> Result<Vec<String>, String> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Ok(Vec::new());
    }
    let mut matches: Vec<(u64, String)> = Vec::new();
    for (id, files) in group_sessions(walk(directory)?) {
        let Some(metadata) = files.iter().find_map(|file| read_metadata(&file.path)) else {
            continue;
        };
        let plain_files = files_of_kind(files, Kind::Plain);
        if plain_files.is_empty() {
            continue;
        }
        if parts_match(&plain_files, &needle)? {
            matches.push((metadata.started_at_ms, id));
        }
    }
    matches.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1)));
    Ok(matches.into_iter().map(|(_, id)| id).collect())
}

/// Whether any line of the plain-text parts contains `needle`.
fn parts_match(files: &[super::LogFile], needle: &str) -> Result<bool, String> {
    let mut budget = MAX_TEXT_BYTES;
    let mut carry: Vec<u8> = Vec::new();
    for file in files {
        if budget == 0 {
            break;
        }
        let mut reader = BufReader::new(open_log(&file.path)?);
        skip_plain_header(&mut reader, &file.path)?;
        let mut chunk = [0u8; 16 * 1024];
        while budget > 0 {
            let want = usize::try_from(budget.min(chunk.len() as u64)).unwrap_or(chunk.len());
            let read = reader.read(&mut chunk[..want]).map_err(|err| {
                format!(
                    "Failed to read terminal log '{}': {err}",
                    file.path.display()
                )
            })?;
            if read == 0 {
                break;
            }
            budget -= read as u64;
            let data = &chunk[..read];
            let mut start = 0;
            for (index, &byte) in data.iter().enumerate() {
                if byte != b'\n' {
                    continue;
                }
                carry.extend_from_slice(&data[start..index]);
                if line_contains(&carry, needle) {
                    return Ok(true);
                }
                carry.clear();
                start = index + 1;
            }
            carry.extend_from_slice(&data[start..]);
        }
    }
    if !carry.is_empty() {
        return Ok(line_contains(&carry, needle));
    }
    Ok(false)
}

fn line_contains(line: &[u8], needle: &str) -> bool {
    String::from_utf8_lossy(line)
        .to_lowercase()
        .contains(needle)
}

static BEARER: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)(Bearer\s+)([A-Za-z0-9._~+/=-]{12,})").ok());
static API_KEY: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"\b(?:ghp_|gho_|github_pat_|sk-|AKIA)[A-Za-z0-9._~+/=-]{12,}").ok()
});
static KEY_VALUE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)\b(password|passwd|token|secret|api_key|apikey|access_token)(\s*(?:=|:)\s*)("[^"\r\n]{4,}"|'[^'\r\n]{4,}'|[^\s"']{4,})"#,
    )
    .ok()
});

/// Replaces credentials in log text with `[REDACTED]`.
pub fn redact_secrets(text: &str) -> String {
    let text = redact_pem_blocks(text);
    let text = replace_with(&BEARER, &text, "${1}[REDACTED]");
    let text = replace_with(&API_KEY, &text, "[REDACTED]");
    replace_with(&KEY_VALUE, &text, "${1}${2}[REDACTED]")
}

fn replace_with(pattern: &LazyLock<Option<Regex>>, text: &str, replacement: &str) -> String {
    match pattern.as_ref() {
        Some(regex) => regex.replace_all(text, replacement).into_owned(),
        None => text.to_string(),
    }
}

fn redact_pem_blocks(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_block = false;
    for segment in text.split_inclusive('\n') {
        let line = segment.strip_suffix('\n').unwrap_or(segment);
        let line = line.strip_suffix('\r').unwrap_or(line);
        let trimmed = line.trim();
        if in_block {
            if trimmed.starts_with("-----END ") && trimmed.ends_with("PRIVATE KEY-----") {
                in_block = false;
            }
            continue;
        }
        if trimmed.starts_with("-----BEGIN ") && trimmed.ends_with("PRIVATE KEY-----") {
            in_block = true;
            out.push_str("[REDACTED]");
            if segment.ends_with('\n') {
                out.push('\n');
            }
            continue;
        }
        out.push_str(segment);
    }
    out
}
