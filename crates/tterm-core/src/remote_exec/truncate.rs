//! Bounded output collection and head+tail truncation for remote commands.
//!
//! A command can print megabytes before it exits. Keeping only the start and
//! end of each stream bounds memory while still showing both the leading
//! context and the trailing error to the caller.

use encoding_rs::CoderResult;

use crate::terminal::encoding::TerminalEncoding;

/// Decoded output and whether the middle was replaced with a marker.
pub(super) struct TruncatedText {
    pub(super) text: String,
    pub(super) truncated: bool,
}

/// One output stream, retaining its head and tail within a byte budget.
pub(super) struct OutputBuffer {
    limit: usize,
    head_cap: usize,
    head: String,
    tail: String,
    total: usize,
}

impl OutputBuffer {
    pub(super) fn new(limit: usize) -> Self {
        let limit = limit.max(1);
        Self {
            limit,
            head_cap: limit / 2,
            head: String::new(),
            // The tail may temporarily hold the whole limit while the stream is
            // still under budget and a multibyte character leaves the head short.
            tail: String::new(),
            total: 0,
        }
    }

    /// Adds decoded text, keeping the first half and the last half once the
    /// total passes the limit.
    pub(super) fn push_str(&mut self, chunk: &str) {
        if chunk.is_empty() {
            return;
        }
        self.total = self.total.saturating_add(chunk.len());
        let mut rest = chunk;
        if self.head.len() < self.head_cap {
            let room = self.head_cap - self.head.len();
            let take = prefix_len(rest, room);
            if take > 0 {
                self.head.push_str(&rest[..take]);
                rest = &rest[take..];
            }
        }
        if rest.is_empty() {
            return;
        }
        self.tail.push_str(rest);
        if self.tail.len() > self.limit {
            let excess = self.tail.len() - self.limit;
            let start = suffix_start(&self.tail, excess);
            self.tail.drain(..start);
        }
    }

    /// Builds the final text, inserting one explanatory line only when the
    /// stream exceeded the limit.
    pub(super) fn finish(self) -> TruncatedText {
        if self.total <= self.limit {
            let mut text = self.head;
            text.push_str(&self.tail);
            return TruncatedText {
                text,
                truncated: false,
            };
        }

        // Reserve room for the marker using the largest possible omitted count
        // so the final text stays within the caller's byte budget.
        let marker_max = truncation_marker(self.total);
        let budget = self.limit.saturating_sub(marker_max.len());
        let head_budget = budget / 2;
        let tail_budget = budget - head_budget;
        let head_len = prefix_len(&self.head, head_budget);
        let tail_len = suffix_len(&self.tail, tail_budget);
        let tail_start = self.tail.len() - tail_len;
        let kept = head_len + tail_len;
        let omitted = self.total.saturating_sub(kept);
        let marker = truncation_marker(omitted);

        let mut text = String::with_capacity(kept + marker.len());
        text.push_str(&self.head[..head_len]);
        text.push_str(&marker);
        text.push_str(&self.tail[tail_start..]);
        TruncatedText {
            text,
            truncated: true,
        }
    }
}

fn truncation_marker(omitted: usize) -> String {
    format!("\n... [truncated {omitted} bytes] ...\n")
}

/// Largest prefix length no longer than `max` that ends on a UTF-8 boundary.
fn prefix_len(text: &str, max: usize) -> usize {
    let mut len = max.min(text.len());
    while len > 0 && !text.is_char_boundary(len) {
        len -= 1;
    }
    len
}

/// Index where removing that many leading bytes would not split a character.
fn suffix_start(text: &str, min_remove: usize) -> usize {
    let mut start = min_remove.min(text.len());
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    start
}

/// Length of the longest suffix no longer than `max` that starts on a boundary.
fn suffix_len(text: &str, max: usize) -> usize {
    if max >= text.len() {
        return text.len();
    }
    let start = suffix_start(text, text.len() - max);
    text.len() - start
}

/// Streaming decoder for a profile's charset, defaulting to lossy UTF-8.
pub(super) struct StreamDecoder {
    mode: DecoderMode,
}

enum DecoderMode {
    Utf8(encoding_rs::Decoder),
    Profile(crate::terminal::encoding::OutputDecoder),
}

impl StreamDecoder {
    pub(super) fn new(encoding: TerminalEncoding) -> Self {
        let mode = match encoding.output_decoder() {
            Some(decoder) => DecoderMode::Profile(decoder),
            None => DecoderMode::Utf8(encoding_rs::UTF_8.new_decoder_without_bom_handling()),
        };
        Self { mode }
    }

    /// Decodes one channel chunk, keeping split multibyte characters pending.
    pub(super) fn decode(&mut self, bytes: &[u8]) -> String {
        match &mut self.mode {
            DecoderMode::Profile(decoder) => {
                String::from_utf8_lossy(&decoder.decode(bytes)).into_owned()
            }
            DecoderMode::Utf8(decoder) => decode_utf8(decoder, bytes, false),
        }
    }

    /// Flushes a trailing incomplete UTF-8 sequence as the replacement char.
    pub(super) fn finish(self) -> String {
        match self.mode {
            DecoderMode::Profile(_) => String::new(),
            DecoderMode::Utf8(mut decoder) => decode_utf8(&mut decoder, &[], true),
        }
    }
}

fn decode_utf8(decoder: &mut encoding_rs::Decoder, bytes: &[u8], last: bool) -> String {
    let mut output = String::with_capacity(bytes.len() * 3 + 4);
    let mut remaining = bytes;
    loop {
        let (result, read, _) = decoder.decode_to_string(remaining, &mut output, last);
        remaining = &remaining[read..];
        match result {
            CoderResult::InputEmpty => break,
            CoderResult::OutputFull => output.reserve(remaining.len() * 3 + 4),
        }
    }
    output
}
