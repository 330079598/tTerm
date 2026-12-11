//! Exporting one tab's terminal text in the shared snapshot shape.
//!
//! The content is the same plain text the save-to-file action writes, with the
//! logical line breaks changed to CRLF and Alacritty's tab-marker cells
//! flattened to one space, not the escape-sequence form the Tauri version
//! serialized. The replay parser moves down on LF without returning to column
//! zero, so LF-only text would staircase every following line. CRLF is what the
//! Tauri serializer writes, so both clients read the same bytes. Persistence
//! and the snapshot module's 32 MiB per-file limit stay in core's
//! `session_restore::scrollback` writer, so this module neither truncates the
//! text nor touches the disk.
//!
//! While a program holds the alternate screen, the plain text cannot describe
//! the screen it drew: the program's cursor moves, erases and mode changes are
//! lost, so a replay shows scrambled output. Such a session therefore exports
//! no content, and the tab id alone is kept so the save still replaces any
//! older snapshot for that tab.

use tterm_core::session_restore::scrollback::ScrollbackSnapshot;
use tterm_terminal::mode::Modes;
use tterm_terminal::terminal::Terminal;

use super::Session;

/// The model's logical text with CRLF line endings and one-space tab markers.
///
/// [`Terminal::buffer_text`] joins logical lines with a bare LF. The replay
/// parser treats LF as a down-only move, so a snapshot written that way puts
/// every following line in the previous line's column. CRLF moves down and
/// returns to column zero, matching what the Tauri serializer writes.
///
/// Alacritty's `put_tab` stores a literal HT in the cell where the tab starts
/// and leaves the cells up to the next stop blank. `row_text` copies every
/// cell, but the legacy replay handler does not forward `put_tab`, so the HT
/// would vanish and pull the rest of the line left. One space keeps the marker
/// cell and therefore every following column in place.
fn snapshot_text(model: &Terminal) -> String {
    model.buffer_text().replace('\t', " ").replace('\n', "\r\n")
}

/// The snapshot of `tab_id`, with the retained scrollback and the visible
/// screen, or no content while the alternate screen is active.
///
/// [`Terminal::buffer_text`] joins a wrapped row without a newline,
/// keeps internal blank lines, drops trailing blank lines, and returns an
/// empty string for a terminal that showed nothing. Its logical line breaks are
/// converted to CRLF; see [`snapshot_text`]. The returned content is not
/// truncated; core's `write_snapshots` owns persistence and the snapshot
/// module's 32 MiB per-file limit. Full-screen programs such as vim and htop
/// draw on the alternate screen with cursor movement and erases that plain
/// text cannot carry, so that screen is left empty rather than replayed
/// garbled.
fn snapshot_for(tab_id: &str, model: &Terminal) -> ScrollbackSnapshot {
    let content = if model.modes().contains(Modes::ALT_SCREEN) {
        String::new()
    } else {
        snapshot_text(model)
    };
    ScrollbackSnapshot {
        tab_id: tab_id.to_owned(),
        content,
    }
}

impl Session {
    /// This tab's retained content in the shared snapshot shape.
    ///
    /// The model outlives a closed transport, so a close path can export the
    /// content before it drops the session. Nothing is persisted here.
    pub fn scrollback_snapshot(&self) -> ScrollbackSnapshot {
        snapshot_for(&self.key.tab_id, &self.state.terminal)
    }
}

#[cfg(test)]
mod tests {
    use tterm_terminal::grid::{CellSize, GridSize};
    use tterm_terminal::mode::Modes;
    use tterm_terminal::terminal::{Config, Scroll, Terminal};

    use super::*;

    fn model(columns: usize, lines: usize) -> Terminal {
        Terminal::new(
            Config {
                scrollback: 100,
                ..Config::default()
            },
            GridSize::new(columns, lines),
            CellSize::new(8, 16),
        )
    }

    #[test]
    fn exports_the_retained_scrollback_and_visible_screen_for_the_tab() {
        let model = model(12, 2);
        for line in ["first", "second", "third", "fourth"] {
            model.write(format!("{line}\r\n").as_bytes());
        }

        let snapshot = snapshot_for("tab-1", &model);

        assert_eq!(snapshot.tab_id, "tab-1");
        assert_eq!(snapshot.content, "first\r\nsecond\r\nthird\r\nfourth\r\n");
    }

    #[test]
    fn an_active_alternate_screen_exports_empty_content_and_keeps_the_tab_id() {
        let model = model(20, 4);
        model.write(b"primary\r\n");
        model.write(b"\x1b[?1049h\x1b[H\x1b[2Jalternate-screen-content");
        assert!(model.modes().contains(Modes::ALT_SCREEN));

        let snapshot = snapshot_for("tab-alt", &model);

        assert_eq!(snapshot.tab_id, "tab-alt");
        assert_eq!(snapshot.content, "");
    }

    #[test]
    fn leaving_the_alternate_screen_exports_the_primary_content_again() {
        let model = model(20, 4);
        model.write(b"primary\r\n");
        model.write(b"\x1b[?1049h\x1b[H\x1b[2Jalternate");
        assert_eq!(snapshot_for("tab", &model).content, "");

        model.write(b"\x1b[?1049l");
        assert!(!model.modes().contains(Modes::ALT_SCREEN));

        assert_eq!(snapshot_for("tab", &model).content, "primary\r\n");
    }

    #[test]
    fn an_empty_terminal_exports_empty_content() {
        let snapshot = snapshot_for("empty", &model(12, 2));

        assert_eq!(snapshot.tab_id, "empty");
        assert_eq!(snapshot.content, "");
    }

    #[test]
    fn line_breaks_and_internal_blank_lines_survive_the_export() {
        let model = model(20, 4);
        model.write(b"one\r\n\r\nthree\r\n");

        assert_eq!(snapshot_for("tab", &model).content, "one\r\n\r\nthree\r\n");
    }

    /// The screenshot in the report: two indent levels and a blank line.
    /// Replaying the exported bytes must put every character back in the
    /// same column instead of moving each line right by the previous length.
    #[test]
    fn a_snapshot_replays_indented_and_blank_lines_in_their_columns() {
        let source = model(24, 6);
        source.write(b"  alpha\r\n\r\n      beta\r\nleft\r\n");
        let snapshot = snapshot_for("tab", &source);

        let replayed = model(24, 6);
        replayed.restore_legacy_history(&snapshot.content, "banner");

        assert_eq!(
            replayed.buffer_text(),
            "  alpha\n\n      beta\nleft\n\n── banner ──\n"
        );
    }

    /// A real write mixes tab markers, a wide character, a wrapped logical
    /// line and ordinary lines. Exporting and replaying it must keep every
    /// visible character in its column.
    #[test]
    fn tab_markers_wide_characters_and_wrapping_keep_their_columns() {
        let source = model(16, 8);
        source.write(b"start\r\nname\t\xe4\xb8\xad\tend\r\nwrap-abcdefghijklmnop\r\nregular\r\n");
        assert_eq!(
            source.buffer_text(),
            "start\nname\t   中\t    end\nwrap-abcdefghijklmnop\nregular\n"
        );

        let snapshot = snapshot_for("tab", &source);
        assert_eq!(
            snapshot.content,
            "start\r\nname    中     end\r\nwrap-abcdefghijklmnop\r\nregular\r\n"
        );

        let replayed = model(16, 8);
        replayed.restore_legacy_history(&snapshot.content, "banner");

        assert_eq!(
            replayed.buffer_text(),
            "start\nname    中     end\nwrap-abcdefghijklmnop\nregular\n\n── banner ──\n"
        );
    }

    #[test]
    fn scrolling_the_viewport_does_not_change_the_exported_content() {
        let model = model(12, 2);
        for line in ["line-1", "line-2", "line-3", "line-4", "line-5"] {
            model.write(format!("{line}\r\n").as_bytes());
        }
        let at_bottom = snapshot_for("tab", &model).content;

        model.scroll(Scroll::Top);

        assert_eq!(snapshot_for("tab", &model).content, at_bottom);
    }
}
