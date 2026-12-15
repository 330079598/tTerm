//! Reads the terminal content Tauri saved for the restored tabs.
//!
//! The files stay owned by the Tauri client: this module only reads them, and
//! the GPUI workspace save must not prune or overwrite them.

use std::collections::HashMap;
use std::path::Path;

use chrono::{Datelike, Local, TimeZone, Timelike};
use tokio::runtime::Handle;
use tterm_core::core::blocking::run_blocking;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_core::session_restore::scrollback::{SavedScrollback, read_legacy_snapshot};

use crate::locale::Locale;
use crate::terminal_demo::session::RestoredHistory;

/// The decompressed content kept for all restored tabs together.
///
/// Each tab is read one at a time, so at most one more snapshot (bounded by
/// the reader's own per-file limit) is decoded transiently while this cap is
/// applied. The retained map is therefore bounded by this value, not by the
/// sum of every snapshot on disk; a tab past the cap starts without history.
const RETAINED_CONTENT_LIMIT: usize = 64 * 1024 * 1024;

/// Reads the snapshots of `tab_ids` off the GPUI thread.
pub(super) fn read_saved(runtime: &Handle, tab_ids: &[String]) -> HashMap<String, SavedScrollback> {
    let dir = match tterm_core::config::paths::get_config_path() {
        // The core snapshot module keeps its files beside the database.
        Ok(config) => config.join("scrollback"),
        Err(error) => {
            eprintln!("tterm-gpui: failed to locate saved terminal content: {error}");
            return HashMap::new();
        }
    };
    let tab_ids = tab_ids.to_vec();
    match runtime.block_on(run_blocking(move || Ok(read_bounded(&dir, &tab_ids)))) {
        Ok(saved) => saved,
        Err(error) => {
            eprintln!("tterm-gpui: failed to read saved terminal content: {error}");
            HashMap::new()
        }
    }
}

fn read_bounded(dir: &Path, tab_ids: &[String]) -> HashMap<String, SavedScrollback> {
    let mut retained = 0usize;
    let mut saved = HashMap::new();
    for tab_id in tab_ids {
        let Some(snapshot) = read_legacy_snapshot(dir, tab_id) else {
            continue;
        };
        let length = snapshot.content.len();
        if retained.saturating_add(length) > RETAINED_CONTENT_LIMIT {
            eprintln!(
                "tterm-gpui: skipping saved content for tab '{tab_id}': the retained content limit was reached"
            );
            continue;
        }
        retained += length;
        saved.insert(snapshot.tab_id.clone(), snapshot);
    }
    saved
}

/// Converts the plain text older GPUI versions saved to the CRLF form.
///
/// `buffer_text` joined logical lines with a bare LF and copied Alacritty's
/// literal HT tab markers. The replay parser turns LF into a down-only move
/// and does not forward `put_tab`, so such a snapshot stairs each following
/// line to the right and drops the tab columns. Only text made of printable
/// characters, HT and LF can be that old format: the Tauri serializer writes
/// CRLF and its content carries escape sequences, so any CR, escape or other
/// control byte keeps the snapshot byte-for-byte for the legacy parser.
///
/// Each tab marker becomes one space, not a tab stop: the HT cell stands for
/// the marker itself, and the blank cells up to the next stop are already in
/// the text, so one space keeps every following column in place.
fn normalize_saved_text(content: String) -> String {
    if !content.contains('\n')
        || content.contains('\r')
        || content
            .chars()
            .any(|ch| ch.is_control() && ch != '\n' && ch != '\t')
    {
        return content;
    }
    content.replace('\t', " ").replace('\n', "\r\n")
}

/// Builds the model input for one tab, or `None` when it showed nothing.
///
/// The collapsed tabs reopen with this too, so a group put away and opened
/// again shows the same banner a restored workspace does.
pub(in crate::terminal_demo::window) fn restored_history(
    locale: &Locale,
    snapshot: SavedScrollback,
) -> Option<RestoredHistory> {
    let content = normalize_saved_text(snapshot.content);
    if content.trim().is_empty() {
        return None;
    }
    let time = format_saved_at(snapshot.saved_at, chrono::Utc::now().timestamp_millis());
    let arguments = [("time", ArgumentValue::Text(time.as_str()))];
    let banner = locale
        .translate(
            TranslationRequest::new(keys::SESSION_HEADER_CONTENT_RESTORED).arguments(&arguments),
        )
        .unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate the restore banner: {error}");
            format!("Restored · saved {time}")
        });
    Some(RestoredHistory { content, banner })
}

/// The Tauri client's `formatSavedAt`: month-day and 24-hour time, with the
/// year in front when it is not the current year.
fn format_saved_at(saved_at: i64, now: i64) -> String {
    let Some(date) = Local.timestamp_millis_opt(saved_at).single() else {
        return String::new();
    };
    let current_year = Local
        .timestamp_millis_opt(now)
        .single()
        .map(|current| current.year());
    let year = if current_year != Some(date.year()) {
        format!("{}-", date.year())
    } else {
        String::new()
    };
    format!(
        "{year}{:02}-{:02} {:02}:{:02}",
        date.month(),
        date.day(),
        date.hour(),
        date.minute()
    )
}

#[cfg(test)]
mod tests {
    use chrono::{Local, TimeZone};
    use tterm_core::i18n::language::Language;
    use tterm_terminal::grid::{CellSize, GridSize};
    use tterm_terminal::terminal::{Config, Terminal};

    use super::{SavedScrollback, format_saved_at, restored_history};
    use crate::locale::Locale;

    /// The frozen Tauri serializer fixture the GPUI reader must not rewrite.
    const FIXTURE: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/gpui-migration/reports/assets/P2-19/legacy.json"
    ));

    fn model() -> Terminal {
        Terminal::new(
            Config::default(),
            GridSize::new(24, 6),
            CellSize::new(8, 16),
        )
    }

    fn restored(content: &str) -> super::RestoredHistory {
        restored_history(
            &Locale::new(Language::En),
            SavedScrollback {
                tab_id: "tab".to_string(),
                content: content.to_string(),
                saved_at: 0,
            },
        )
        .expect("the snapshot is restored")
    }

    /// Older GPUI snapshots joined logical lines with LF only. The replay
    /// parser treats LF as a down-only move, so a round trip through the
    /// real import must still put each line back in its original column.
    #[test]
    fn an_old_plain_text_snapshot_replays_in_its_original_columns() {
        let old = "  alpha\n\n      beta\nleft\n";
        assert!(!old.contains('\r'));

        let restored = restored(old);
        let replayed = model();
        replayed.restore_legacy_history(&restored.content, &restored.banner);

        assert_eq!(
            replayed.buffer_text(),
            format!("{old}\n── {} ──\n", restored.banner)
        );
    }

    /// Before the CRLF fix, a GPUI snapshot also carried Alacritty's tab
    /// markers as a literal HT followed by blank cells. Each marker must
    /// become one space, not a tab stop, so the rest of the line stays put.
    #[test]
    fn an_old_lf_snapshot_with_tab_markers_replays_in_its_columns() {
        let old = "name\t   中\t    end\nregular\n";

        let restored = restored(old);
        assert_eq!(restored.content, "name    中     end\r\nregular\r\n");

        let replayed = model();
        replayed.restore_legacy_history(&restored.content, &restored.banner);

        assert_eq!(
            replayed.buffer_text(),
            format!("name    中     end\nregular\n\n── {} ──\n", restored.banner)
        );
    }

    /// A Tauri snapshot carries CRLF and escape sequences. Normalizing it
    /// would change the bytes the parser draws, so the reader must pass it on
    /// untouched.
    #[test]
    fn a_tauri_snapshot_reaches_the_import_unchanged() {
        let fixture: serde_json::Value = serde_json::from_str(FIXTURE).expect("frozen fixture");
        let serialized = fixture["serialized"]
            .as_str()
            .expect("serialized content")
            .to_string();
        assert!(serialized.contains('\r') && serialized.contains("\u{1b}[31m"));

        assert_eq!(restored(&serialized).content, serialized);
        let other_control = "first\n\u{7}second\n";
        assert_eq!(restored(other_control).content, other_control);
        let ansi_without_cr = "first\n\u{1b}[31mred\n";
        assert_eq!(restored(ansi_without_cr).content, ansi_without_cr);
    }

    #[test]
    fn saved_at_uses_the_tauri_date_shape() {
        let now = Local
            .with_ymd_and_hms(2026, 11, 24, 9, 30, 0)
            .single()
            .unwrap()
            .timestamp_millis();
        let same_year = Local
            .with_ymd_and_hms(2026, 1, 2, 3, 4, 0)
            .single()
            .unwrap()
            .timestamp_millis();
        let earlier_year = Local
            .with_ymd_and_hms(2025, 10, 25, 14, 3, 0)
            .single()
            .unwrap()
            .timestamp_millis();

        assert_eq!(format_saved_at(same_year, now), "01-02 03:04");
        assert_eq!(format_saved_at(earlier_year, now), "2025-10-25 14:03");
    }
}
