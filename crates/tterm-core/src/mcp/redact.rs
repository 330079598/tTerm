//! Credential redaction for output returned over MCP.
//!
//! Exact occurrences of saved secrets of at least six characters are replaced
//! with `[redacted]`. Short values are left alone because redacting them would
//! mangle ordinary words in command output and give a false sense of safety.

/// The shortest secret length that is redacted.
pub const MIN_SECRET_LEN: usize = 6;
/// The replacement written for every matched secret.
pub const REDACTED: &str = "[redacted]";

/// Replaces exact occurrences of the given secrets in one complete text.
pub fn redact_text<S: AsRef<str>>(text: &str, secrets: &[S]) -> String {
    let mut redactor = StreamRedactor::new(secrets);
    let mut output = redactor.push(text);
    output.push_str(&redactor.finish());
    output
}

/// Redacts secrets across streamed chunks without splitting UTF-8 characters.
///
/// A suffix shorter than the longest secret is held until the next chunk or
/// until `finish`, so a secret split across chunk boundaries is still caught.
#[derive(Debug, Clone)]
pub struct StreamRedactor {
    secrets: Vec<String>,
    max_secret_len: usize,
    pending: String,
}

impl StreamRedactor {
    /// Builds a redactor from all candidate secrets.
    pub fn new<S: AsRef<str>>(secrets: &[S]) -> Self {
        let mut collected: Vec<String> = secrets
            .iter()
            .map(|secret| secret.as_ref())
            .filter(|secret| secret.chars().count() >= MIN_SECRET_LEN)
            .map(str::to_string)
            .collect();
        collected.sort_by(|left, right| right.len().cmp(&left.len()).then_with(|| left.cmp(right)));
        collected.dedup();
        let max_secret_len = collected.first().map_or(0, String::len);
        Self {
            secrets: collected,
            max_secret_len,
            pending: String::new(),
        }
    }

    /// Adds the next chunk and returns the portion that is safe to emit.
    pub fn push(&mut self, chunk: &str) -> String {
        self.pending.push_str(chunk);
        self.drain(false)
    }

    /// Flushes the held suffix after the final chunk.
    pub fn finish(mut self) -> String {
        self.drain(true)
    }

    fn drain(&mut self, flush_all: bool) -> String {
        if self.secrets.is_empty() {
            return std::mem::take(&mut self.pending);
        }
        let input = std::mem::take(&mut self.pending);
        let mut output = String::new();
        let mut index = 0;
        while index < input.len() {
            if !flush_all && input.len() - index < self.max_secret_len {
                break;
            }
            let rest = &input[index..];
            let matched_len = self
                .secrets
                .iter()
                .find(|secret| rest.starts_with(secret.as_str()))
                .map(String::len);
            if let Some(secret_len) = matched_len {
                output.push_str(REDACTED);
                index += secret_len;
                continue;
            }
            let Some(ch) = rest.chars().next() else {
                break;
            };
            output.push(ch);
            index += ch.len_utf8();
        }
        self.pending.push_str(&input[index..]);
        output
    }
}
