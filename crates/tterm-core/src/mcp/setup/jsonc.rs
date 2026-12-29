//! Comment detection and read-only cleanup for JSONC configuration files.
//!
//! Files with comments are never rewritten. These helpers let status detection
//! read a commented file without changing it, while edits refuse it.

/// Whether `text` contains a line or block comment outside a string.
pub(super) fn contains_comments(text: &str) -> bool {
    scan(text, false).1
}

/// Removes comments and trailing commas for read-only parsing.
pub(super) fn strip_for_read(text: &str) -> String {
    remove_trailing_commas(&scan(text, true).0)
}

fn scan(text: &str, keep: bool) -> (String, bool) {
    let chars: Vec<char> = text.chars().collect();
    let mut output = String::with_capacity(text.len());
    let mut found = false;
    let mut in_string = false;
    let mut index = 0;
    while index < chars.len() {
        let character = chars[index];
        if in_string {
            if keep {
                output.push(character);
            }
            if character == '\\' && index + 1 < chars.len() {
                if keep {
                    output.push(chars[index + 1]);
                }
                index += 2;
                continue;
            }
            if character == '"' {
                in_string = false;
            }
            index += 1;
            continue;
        }
        if character == '"' {
            in_string = true;
            if keep {
                output.push(character);
            }
            index += 1;
            continue;
        }
        if character == '/' && chars.get(index + 1) == Some(&'/') {
            found = true;
            index += 2;
            while index < chars.len() && chars[index] != '\n' {
                index += 1;
            }
            continue;
        }
        if character == '/' && chars.get(index + 1) == Some(&'*') {
            found = true;
            index += 2;
            while index + 1 < chars.len() && !(chars[index] == '*' && chars[index + 1] == '/') {
                if keep && chars[index] == '\n' {
                    output.push('\n');
                }
                index += 1;
            }
            index = if index + 1 < chars.len() {
                index + 2
            } else {
                chars.len()
            };
            continue;
        }
        if keep {
            output.push(character);
        }
        index += 1;
    }
    (output, found)
}

fn remove_trailing_commas(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut output = String::with_capacity(text.len());
    let mut in_string = false;
    let mut index = 0;
    while index < chars.len() {
        let character = chars[index];
        if in_string {
            output.push(character);
            if character == '\\' && index + 1 < chars.len() {
                output.push(chars[index + 1]);
                index += 2;
                continue;
            }
            if character == '"' {
                in_string = false;
            }
            index += 1;
            continue;
        }
        if character == '"' {
            in_string = true;
            output.push(character);
            index += 1;
            continue;
        }
        if character == ',' {
            let mut next = index + 1;
            while next < chars.len() && chars[next].is_whitespace() {
                next += 1;
            }
            if matches!(chars.get(next), Some('}') | Some(']')) {
                index += 1;
                continue;
            }
        }
        output.push(character);
        index += 1;
    }
    output
}
