//! Exporting one tab's terminal content in the shared snapshot shape.
//!
//! The model writes the content as display-only ANSI, the form the Tauri
//! serializer uses: the visible text with SGR runs carrying each cell's color
//! and attributes, and CRLF between logical lines. A restart needs those runs,
//! because plain text would drop the red and dim styling the session showed.
//! Persistence and the snapshot module's 32 MiB per-file limit stay in core's
//! `session_restore::scrollback` writer, so this module neither truncates the
//! content nor touches the disk. The save-to-file action still writes plain
//! text and is unaffected by this snapshot format.
//!
//! The alternate screen is left out: its cursor moves, erases and mode changes
//! are outside the display-only format, so a replay would show scrambled
//! output. The model returns empty content there, and the tab id alone is kept
//! so the save still replaces any older snapshot for that tab.

use tterm_core::session_restore::scrollback::ScrollbackSnapshot;
use tterm_terminal::terminal::Terminal;

use super::Session;

/// The snapshot of `tab_id`, with the retained scrollback and the visible
/// screen as display-only ANSI, or no content while the alternate screen is
/// active.
///
/// [`Terminal::scrollback_snapshot_ansi`] owns the encoding: SGR runs around
/// the cells, CRLF between logical lines, background-colored blanks where the
/// screen showed them, and an empty string for a terminal that showed
/// nothing or is on the alternate screen. The returned content is not
/// truncated; core's `write_snapshots` owns persistence and the snapshot
/// module's 32 MiB per-file limit. Full-screen programs such as vim and htop
/// draw on the alternate screen with cursor movement and erases that the
/// display-only format does not carry, so that screen is left empty rather
/// than replayed garbled.
fn snapshot_for(tab_id: &str, model: &Terminal) -> ScrollbackSnapshot {
    ScrollbackSnapshot {
        tab_id: tab_id.to_owned(),
        content: model.scrollback_snapshot_ansi(),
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
    use tterm_terminal::color::{Color, NamedColor};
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

    /// Replays a snapshot the way the next launch reads it back.
    fn replay(content: &str, columns: usize, lines: usize) -> Terminal {
        let replayed = model(columns, lines);
        replayed.restore_legacy_history(content, "banner");
        replayed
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
        assert_eq!(
            replay(&snapshot.content, 12, 2).buffer_text(),
            "first\nsecond\nthird\nfourth\n\n── banner ──\n"
        );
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

        let snapshot = snapshot_for("tab", &model);
        assert_eq!(snapshot.content, "primary\r\n");
        assert_eq!(
            replay(&snapshot.content, 20, 4).buffer_text(),
            "primary\n\n── banner ──\n"
        );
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

        let snapshot = snapshot_for("tab", &model);
        assert_eq!(snapshot.content, "one\r\n\r\nthree\r\n");
        assert_eq!(
            replay(&snapshot.content, 20, 4).buffer_text(),
            "one\n\nthree\n\n── banner ──\n"
        );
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
        assert_eq!(
            replay(&snapshot.content, 16, 8).buffer_text(),
            "start\nname    中     end\nwrap-abcdefghijklmnop\nregular\n\n── banner ──\n"
        );
    }

    /// The export must carry each run's SGR color, and the reset after a run
    /// must leave the later cells at the default color instead of staining the
    /// rest of the line.
    #[test]
    fn colors_survive_the_export_and_the_reset_returns_to_the_default() {
        let source = model(20, 4);
        source.write(b"\x1b[31mred\x1b[0m plain\r\n");

        let snapshot = snapshot_for("tab", &source);
        let replayed = replay(&snapshot.content, 20, 4);
        assert_eq!(replayed.buffer_text(), "red plain\n\n── banner ──\n");

        replayed.scroll(Scroll::Top);
        let frame = replayed.snapshot();
        let row = frame.row(0).expect("the red row");
        for column in 0..3 {
            assert_eq!(
                row.cell(column).map(|cell| cell.foreground),
                Some(Color::Named(NamedColor::Red)),
                "column {column} lost its color: {:?}",
                snapshot.content
            );
        }
        for column in [3, 4] {
            assert_eq!(
                row.cell(column).map(|cell| cell.foreground),
                Some(Color::Named(NamedColor::Foreground)),
                "column {column} kept the red run's color: {:?}",
                snapshot.content
            );
        }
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
