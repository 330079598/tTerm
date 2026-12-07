//! File names for terminal text the user saves from a tab.
//!
//! The name is the tab's name in front of the local time, made safe for a
//! file system on any platform, because the tab's name is whatever the shell
//! or the connection called it. This mirrors `terminalTextFileName` in
//! `src/lib/terminalText.ts`, so both clients save the same name.

use chrono::{DateTime, Local};

/// The characters Windows rejects in a file name. POSIX systems accept most
/// of them, but a saved terminal's name must survive a copy to any client.
const FORBIDDEN_CHARS: [char; 9] = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

/// The name a saved terminal's text file gets: the sanitized tab name and
/// the local time, as `{name}-{YYYYMMDD}-{HHMMSS}.txt`.
///
/// Every character below a space, and every character Windows forbids, becomes
/// an underscore. A name that is empty after trimming falls back to
/// `terminal`, so the timestamp alone still names the file.
pub fn terminal_text_file_name(name: &str, now: DateTime<Local>) -> String {
    let sanitized: String = name
        .chars()
        .map(|character| {
            if character < ' ' || FORBIDDEN_CHARS.contains(&character) {
                '_'
            } else {
                character
            }
        })
        .collect();
    let trimmed = sanitized.trim();
    let stem = if trimmed.is_empty() {
        "terminal"
    } else {
        trimmed
    };
    format!("{stem}-{}.txt", now.format("%Y%m%d-%H%M%S"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> DateTime<Local> {
        Local
            .with_ymd_and_hms(year, month, day, hour, minute, second)
            .single()
            .expect("an unambiguous local time")
    }

    #[test]
    fn a_tab_name_and_the_time_name_the_file() {
        assert_eq!(
            terminal_text_file_name("prod/api: 1", at(2026, 10, 10, 9, 5, 7)),
            "prod_api_ 1-20261010-090507.txt"
        );
    }

    #[test]
    fn forbidden_windows_characters_become_underscores() {
        assert_eq!(
            terminal_text_file_name("a<b>c:d\"e/f\\g|h?i*j", at(2026, 1, 2, 3, 4, 5)),
            "a_b_c_d_e_f_g_h_i_j-20260102-030405.txt"
        );
    }

    #[test]
    fn control_characters_become_underscores() {
        assert_eq!(
            terminal_text_file_name("line\tone\ntwo\x1b", at(2026, 1, 2, 3, 4, 5)),
            "line_one_two_-20260102-030405.txt"
        );
    }

    #[test]
    fn a_whitespace_only_name_falls_back_to_terminal() {
        // A tab is a control character, so it becomes `_` and is not trimmed;
        // only real spaces reach the fallback, as in the React helper.
        for name in ["  ", " ", ""] {
            assert_eq!(
                terminal_text_file_name(name, at(2026, 1, 2, 3, 4, 5)),
                "terminal-20260102-030405.txt"
            );
        }
    }

    #[test]
    fn the_timestamp_is_zero_padded() {
        assert_eq!(
            terminal_text_file_name("tab", at(2026, 1, 2, 3, 4, 5)),
            "tab-20260102-030405.txt"
        );
    }
}
