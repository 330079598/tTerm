//! Exporting one tab's terminal text in the shared snapshot shape.
//!
//! The content is the same plain text the save-to-file action writes, not the
//! escape-sequence form the Tauri version serialized. Persistence and the
//! snapshot module's 32 MiB per-file limit stay in core's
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

/// The snapshot of `tab_id`, with the retained scrollback and the visible
/// screen, or no content while the alternate screen is active.
///
/// [`Terminal::buffer_text`] joins a wrapped row without a newline,
/// keeps internal blank lines, drops trailing blank lines, and returns an
/// empty string for a terminal that showed nothing. The returned content is
/// not truncated; core's `write_snapshots` owns persistence and the snapshot
/// module's 32 MiB per-file limit. Full-screen programs such as vim and htop
/// draw on the alternate screen with cursor movement and erases that plain
/// text cannot carry, so that screen is left empty rather than replayed
/// garbled.
fn snapshot_for(tab_id: &str, model: &Terminal) -> ScrollbackSnapshot {
    let content = if model.modes().contains(Modes::ALT_SCREEN) {
        String::new()
    } else {
        model.buffer_text()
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
        assert_eq!(snapshot.content, "first\nsecond\nthird\nfourth\n");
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

        assert_eq!(snapshot_for("tab", &model).content, "primary\n");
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

        assert_eq!(snapshot_for("tab", &model).content, "one\n\nthree\n");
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
