//! Display-safe rendering for untrusted approval text.
//!
//! Control characters can reposition the cursor, change colours or reorder
//! text visually, so the dialog shows them as escape sequences instead.

/// Escapes control characters and Unicode bidi overrides for display.
///
/// Newlines stay as line breaks so multi-line commands remain readable; tabs
/// and every other control character become visible escape sequences.
pub(crate) fn visible_text(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    for character in input.chars() {
        match character {
            '\n' => output.push('\n'),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            '\u{001b}' => output.push_str("\\x1b"),
            c if is_bidi_override(c) || c.is_control() => {
                output.push_str(&format!("\\u{{{:04x}}}", c as u32));
            }
            c => output.push(c),
        }
    }
    output
}

fn is_bidi_override(character: char) -> bool {
    matches!(character, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}
