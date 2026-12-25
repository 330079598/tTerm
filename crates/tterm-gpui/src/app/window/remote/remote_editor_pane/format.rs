//! Keeps a remote file's byte-order mark and line endings across a save.
//!
//! The editor works on one normalized text: no leading byte-order mark and a
//! single `\n` between lines. A load records what the file used, so a save can
//! put it back instead of turning a Windows file into a whole-file diff. A
//! file that mixes line endings keeps its original text as well, so a load
//! followed by a save of unchanged text writes the very same bytes.

/// The character a leading UTF-8 byte-order mark decodes to in a `String`.
const BOM: char = '\u{feff}';

/// A line ending every line of a file shares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum UniformLineEnding {
    /// `\n`, the ending the editor itself uses.
    Lf,
    /// `\r\n`.
    Crlf,
    /// `\r`.
    Cr,
}

impl UniformLineEnding {
    /// The text one `\n` of the normalized text becomes.
    fn text(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::Crlf => "\r\n",
            Self::Cr => "\r",
        }
    }
}

/// The line endings a file used when it was read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum LineEnding {
    /// Every line break is `\n`, or the file has none. This is what an editor
    /// that never loaded a file uses.
    #[default]
    Lf,
    /// Every line break is `\r\n`.
    Crlf,
    /// Every line break is `\r`.
    Cr,
    /// The file mixes line endings, which one uniform ending cannot rebuild.
    /// An edit therefore writes `fallback` on every line, and a save that
    /// changes nothing writes the original text instead.
    Mixed {
        /// The ending an edited file is written with.
        fallback: UniformLineEnding,
    },
}

impl LineEnding {
    /// The ending a save writes: the file's own, or the fallback an edited
    /// mixed file adopted.
    fn uniform(self) -> UniformLineEnding {
        match self {
            Self::Lf => UniformLineEnding::Lf,
            Self::Crlf => UniformLineEnding::Crlf,
            Self::Cr => UniformLineEnding::Cr,
            Self::Mixed { fallback } => fallback,
        }
    }
}

/// A file whose mixed line endings cannot be rebuilt from its normalized
/// text, so the text it was read as is kept beside the bytes to restore.
#[derive(Clone, Debug, PartialEq, Eq)]
struct OriginalDocument {
    /// The whole file as it was read, byte-order mark included.
    raw: String,
    /// That file with the mark removed and every line break written as `\n`.
    normalized: String,
}

/// What a loaded file used beyond its text: a byte-order mark and line
/// endings, plus the original text when neither rule can rebuild it.
///
/// The default is a file without a mark that uses `\n`, which is what an
/// editor that was never given a file writes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct DocumentFormat {
    /// Whether the file started with a UTF-8 byte-order mark.
    pub(super) has_bom: bool,
    /// The line endings the file used.
    pub(super) line_ending: LineEnding,
    /// The untouched file, kept only while the line endings are mixed.
    original: Option<OriginalDocument>,
}

impl DocumentFormat {
    /// Reads a file's text into the normalized text the editor works on, and
    /// records what a save has to put back.
    ///
    /// A lone `\r` is a line break of its own here, so a file saved by an old
    /// Mac editor opens with its lines apart rather than as one long line.
    pub(super) fn decode(raw: &str) -> (Self, String) {
        let (has_bom, body) = match raw.strip_prefix(BOM) {
            Some(body) => (true, body),
            None => (false, raw),
        };
        let (line_ending, normalized) = scan_line_endings(body);
        let original = matches!(line_ending, LineEnding::Mixed { .. }).then(|| OriginalDocument {
            raw: raw.to_owned(),
            normalized: normalized.clone(),
        });
        (
            Self {
                has_bom,
                line_ending,
                original,
            },
            normalized,
        )
    }

    /// Writes the normalized text back the way the file on the server has it.
    ///
    /// An untouched mixed file is written from the text that was read, so
    /// every original line ending and the mark come back exactly. Anything
    /// else uses one ending throughout, which is the only shape a single
    /// `\n` per line can describe.
    pub(super) fn encode(&self, normalized: &str) -> String {
        if let Some(original) = &self.original
            && normalized == original.normalized
        {
            return original.raw.clone();
        }
        let newline = self.line_ending.uniform().text();
        let mut encoded = String::with_capacity(normalized.len());
        if self.has_bom {
            encoded.push(BOM);
        }
        if newline == "\n" {
            encoded.push_str(normalized);
            return encoded;
        }
        for (index, line) in normalized.split('\n').enumerate() {
            if index > 0 {
                encoded.push_str(newline);
            }
            encoded.push_str(line);
        }
        encoded
    }

    /// Takes the file a save left on the server, so the next save writes what
    /// the server actually holds.
    ///
    /// A mixed file that was edited is now a uniform one, and decoding its
    /// bytes says so; the original text it used to keep is dropped with it.
    pub(super) fn mark_saved(&mut self, saved_normalized: &str, saved_raw: &str) {
        let (format, normalized) = Self::decode(saved_raw);
        // A carriage return the user typed inside a line is not a line break
        // the editor text shows, so decoding the written bytes can disagree
        // with it. The recorded format then stays as it was, and the next
        // save goes through the same fallback the last one used.
        if normalized == saved_normalized {
            *self = format;
        }
    }
}

/// Builds the normalized text and counts each line ending in one pass, so a
/// large file is read once and a lone `\r` cannot escape as a stray byte.
fn scan_line_endings(body: &str) -> (LineEnding, String) {
    let mut normalized = String::with_capacity(body.len());
    let mut crlf = 0_usize;
    let mut lf = 0_usize;
    let mut cr = 0_usize;
    let mut characters = body.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\r' if characters.peek() == Some(&'\n') => {
                characters.next();
                crlf += 1;
                normalized.push('\n');
            }
            '\r' => {
                cr += 1;
                normalized.push('\n');
            }
            '\n' => {
                lf += 1;
                normalized.push('\n');
            }
            other => normalized.push(other),
        }
    }
    let line_ending = match (crlf > 0, lf > 0, cr > 0) {
        (true, false, false) => LineEnding::Crlf,
        (false, true, false) | (false, false, false) => LineEnding::Lf,
        (false, false, true) => LineEnding::Cr,
        _ => LineEnding::Mixed {
            fallback: dominant(crlf, lf, cr),
        },
    };
    (line_ending, normalized)
}

/// The ending an edited mixed file adopts: the most common one, with a tie
/// going to `\n`, which a Unix save leaves alone and a reader is most likely
/// to expect.
fn dominant(crlf: usize, lf: usize, cr: usize) -> UniformLineEnding {
    if lf >= crlf && lf >= cr {
        UniformLineEnding::Lf
    } else if crlf >= cr {
        UniformLineEnding::Crlf
    } else {
        UniformLineEnding::Cr
    }
}
