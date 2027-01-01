//! Byte-oriented matching for built-in rules with ASCII word boundaries.

use std::borrow::Cow;

use super::{
    ERRORS, HighlightRule, IPV4_PATTERN, IPV6_PATTERN, MAC_PATTERN, MAX_HIGHLIGHT_TEXT, SUCCESS,
    WARNINGS,
};

/// Each of these BMP ranges contains only non-word characters under the
/// built-in JS rules. None can case-fold to a pattern character. A single
/// non-space delimiter preserves both UTF-16 positions and "timed out".
/// Other scripts and custom expressions still see the original UTF-16.
pub(super) fn input(text: &str) -> Option<Cow<'_, str>> {
    let prefix = &text.as_bytes()[..text.len().min(MAX_HIGHLIGHT_TEXT)];
    if prefix.is_ascii() {
        return Some(Cow::Borrowed(&text[..prefix.len()]));
    }
    let mut result = String::with_capacity(prefix.len());
    for ch in text.chars().take(MAX_HIGHLIGHT_TEXT) {
        result.push(match ch {
            '\0'..='\x7f' => ch,
            '\u{3000}'..='\u{303f}' | '\u{3400}'..='\u{9fff}' | '\u{ff01}'..='\u{ff60}' => '\0',
            _ => return None,
        });
    }
    Some(Cow::Owned(result))
}

#[derive(Clone, Debug)]
pub(super) enum Matcher {
    Words(regex::Regex),
    Ipv4,
    Ipv6,
    Mac,
}

impl Matcher {
    pub(super) fn compile(rule: &HighlightRule) -> Option<Self> {
        // The UI lets users edit built-ins without changing their IDs.
        if rule.kind != "regex" || rule.case_sensitive {
            return None;
        }
        match (rule.pattern.as_str(), rule.whole_word) {
            // Each alternative starts and ends with a word character, so on
            // ASCII the two JS lookarounds are exactly word boundaries.
            (pattern @ (ERRORS | WARNINGS | SUCCESS), true) => {
                regex::Regex::new(&format!(r"(?i-u)\b(?:{pattern})\b"))
                    .ok()
                    .map(Self::Words)
            }
            (IPV4_PATTERN, false) => Some(Self::Ipv4),
            (IPV6_PATTERN, false) => Some(Self::Ipv6),
            (MAC_PATTERN, false) => Some(Self::Mac),
            _ => None,
        }
    }

    /// Address separators can rule out a match. The JS engine still decides
    /// address boundaries, lookahead, compression and optional prefix lengths.
    fn possible_address(&self, text: &str) -> bool {
        let has = |sep, count: usize| {
            memchr::memchr_iter(sep, text.as_bytes())
                .nth(count - 1)
                .is_some()
        };
        match self {
            Self::Ipv4 => has(b'.', 3),
            Self::Ipv6 => has(b':', 2),
            Self::Mac => text.len() >= 14 && (has(b':', 5) || has(b'-', 5) || has(b'.', 2)),
            Self::Words(_) => false,
        }
    }

    pub(super) fn scan(
        &self,
        text: &str,
        regex: &regress::Regex,
        mut accept: impl FnMut(usize, usize) -> bool,
    ) {
        if let Self::Words(words) = self {
            for m in words.find_iter(text) {
                if !accept(m.start(), m.end()) {
                    break;
                }
            }
            return;
        }
        if !self.possible_address(text) {
            return;
        }
        // Whitespace is excluded from every address and its boundary checks.
        // Preserve punctuation within each field so JS lookarounds see it.
        let mut start = 0;
        for field in text.split(|c: char| c.is_ascii_whitespace()) {
            if self.possible_address(field) {
                for m in regex.find_iter_ascii(field) {
                    if !accept(start + m.start(), start + m.end()) {
                        return;
                    }
                }
            }
            start += field.len() + 1;
        }
    }
}
