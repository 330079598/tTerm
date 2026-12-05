//! Keyword highlight behaviour through the overlay, the paint ink and the view.
//!
//! The model is the production one and the rules are the production matcher,
//! so these tests describe what a frame paints rather than a reimplementation.
//! The cache tests read the overlay's counters: a hit means no regex ran.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::TestAppContext;
use tterm_terminal::grid::{CellSize, GridSize};
use tterm_terminal::keyword_highlight::{HighlightRule, HighlightSet, builtin_highlight_set};
use tterm_terminal::mode::Modes;
use tterm_terminal::palette::{Rgba, TerminalPalette};
use tterm_terminal::terminal::{Config, Terminal};

use super::TerminalViewConfig;
use super::highlight::{
    KeywordHighlightOverlay, KeywordHighlightPolicy, VisibleHighlightSpan, highlight_ink,
    palette_to_highlight_palette, parse_hex_rgba,
};
use super::input_tests::Harness;
use super::paint::cell_ink;
use super::search::{MATCH_FOREGROUND, VisibleSearchSpan};

fn rule(overrides: impl FnOnce(&mut HighlightRule)) -> HighlightRule {
    let mut rule = HighlightRule {
        id: "rule".into(),
        enabled: true,
        pattern: "error".into(),
        kind: "keyword".into(),
        case_sensitive: false,
        whole_word: false,
        foreground: Some("red".into()),
        background: None,
    };
    overrides(&mut rule);
    rule
}

fn keyword(pattern: &str, foreground: &str) -> HighlightRule {
    rule(|rule| {
        rule.pattern = pattern.into();
        rule.foreground = Some(foreground.into());
    })
}

fn set(rules: Vec<HighlightRule>) -> HighlightSet {
    HighlightSet {
        id: "set".into(),
        name: "Set".into(),
        rules,
    }
}

fn policy(rules: Vec<HighlightRule>) -> KeywordHighlightPolicy {
    KeywordHighlightPolicy {
        set: Some(set(rules)),
        alternate_screen: false,
    }
}

fn model(columns: usize, screen: usize) -> Terminal {
    Terminal::new(
        Config::default(),
        GridSize::new(columns, screen),
        CellSize::new(8, 16),
    )
}

fn overlay(policy: KeywordHighlightPolicy) -> KeywordHighlightOverlay {
    KeywordHighlightOverlay::new(policy, &TerminalPalette::default())
}

fn span(start: usize, len: usize, foreground: Option<Rgba>) -> VisibleHighlightSpan {
    VisibleHighlightSpan {
        start,
        len,
        foreground,
        background: None,
    }
}

#[test]
fn keyword_and_regex_rules_map_to_columns_and_colors() {
    let palette = TerminalPalette::default();
    let policy = KeywordHighlightPolicy {
        set: Some(set(vec![
            keyword("error", "red"),
            rule(|rule| {
                rule.id = "custom".into();
                rule.kind = "regex".into();
                rule.pattern = r"#\d+".into();
                rule.foreground = Some("#123456".into());
                rule.background = Some("#0a0b0c".into());
            }),
        ])),
        alternate_screen: false,
    };
    let model = model(40, 4);
    model.write(b"an error #42 here\r\n");
    let mut overlay = KeywordHighlightOverlay::new(policy, &palette);
    let visible = overlay.visible(&model.snapshot());

    assert_eq!(visible.span_count(), 2);
    assert_eq!(
        visible.row(0),
        [
            span(3, 5, Some(palette.red)),
            VisibleHighlightSpan {
                start: 9,
                len: 3,
                foreground: Some(Rgba::rgb(0x12, 0x34, 0x56)),
                background: Some(Rgba::rgb(0x0a, 0x0b, 0x0c)),
            },
        ]
    );
    assert!(visible.row(1).is_empty());
}

#[test]
fn an_earlier_rule_wins_an_overlapping_match() {
    let palette = TerminalPalette::default();
    let model = model(20, 3);
    model.write(b"error\r\n");
    let mut overlay = overlay(policy(vec![
        keyword("error", "red"),
        rule(|rule| {
            rule.kind = "regex".into();
            rule.pattern = r"err\w+".into();
            rule.foreground = Some("yellow".into());
        }),
    ]));
    let visible = overlay.visible(&model.snapshot());

    assert_eq!(visible.row(0), [span(0, 5, Some(palette.red))]);
}

#[test]
fn a_wrapped_line_matches_across_the_row_boundary() {
    let palette = TerminalPalette::default();
    let model = model(10, 5);
    model.write(b"abcdefghERRORabcdefgh\r\n");
    let snapshot = model.snapshot();
    let wrapped = snapshot
        .row(0)
        .and_then(|row| row.cells().last())
        .is_some_and(|cell| cell.attributes.wrapline);
    assert!(wrapped, "the terminal wrapped the line at the last cell");

    let mut overlay = overlay(policy(vec![keyword("ERROR", "red")]));
    let visible = overlay.visible(&snapshot);
    assert_eq!(visible.row(0), [span(8, 2, Some(palette.red))]);
    assert_eq!(visible.row(1), [span(0, 3, Some(palette.red))]);
    assert!(visible.row(2).is_empty());
}

#[test]
fn program_colored_cells_are_skipped() {
    let palette = TerminalPalette::default();
    let model = model(30, 4);
    // Plain, red foreground, inverse and plain again.
    model.write(b"error \x1b[31merror\x1b[0m \x1b[7merror\x1b[0m error\r\n");
    let mut overlay = overlay(policy(vec![keyword("error", "red")]));
    let visible = overlay.visible(&model.snapshot());

    assert_eq!(
        visible.row(0),
        [
            span(0, 5, Some(palette.red)),
            span(18, 5, Some(palette.red))
        ]
    );
}

#[test]
fn the_alternate_screen_is_skipped_unless_enabled() {
    let palette = TerminalPalette::default();
    let model = model(20, 3);
    model.write(b"\x1b[?1049herror\r\n");
    let snapshot = model.snapshot();
    assert!(snapshot.modes().contains(Modes::ALT_SCREEN));

    let mut suppressed = overlay(policy(vec![keyword("error", "red")]));
    assert!(suppressed.visible(&snapshot).is_empty());

    let mut enabled = KeywordHighlightOverlay::new(
        KeywordHighlightPolicy {
            set: Some(set(vec![keyword("error", "red")])),
            alternate_screen: true,
        },
        &palette,
    );
    assert_eq!(
        enabled.visible(&snapshot).row(0),
        [span(0, 5, Some(palette.red))]
    );
}

#[test]
fn selection_and_search_override_highlight_ink() {
    let cell = Rgba::rgb(0xd7, 0xdd, 0xe8);
    let highlight = Rgba::rgb(0xff, 0x00, 0x00);
    let selection = Rgba::rgb(0x00, 0x00, 0xff);
    let highlights = [VisibleHighlightSpan {
        start: 2,
        len: 4,
        foreground: Some(highlight),
        background: None,
    }];
    let matches = [VisibleSearchSpan {
        start: 4,
        end: 5,
        active: false,
    }];

    assert_eq!(highlight_ink(&highlights, 3, cell), highlight);
    assert_eq!(highlight_ink(&highlights, 6, cell), cell);
    // Cell color, then highlight, then selection, then the search match.
    assert_eq!(cell_ink(0, cell, false, None, &highlights, &[]), cell);
    assert_eq!(cell_ink(3, cell, false, None, &highlights, &[]), highlight);
    assert_eq!(
        cell_ink(3, cell, true, Some(selection), &highlights, &[]),
        selection
    );
    assert_eq!(cell_ink(3, cell, true, None, &highlights, &[]), cell);
    assert_eq!(
        cell_ink(3, cell, false, None, &highlights, &matches),
        highlight
    );
    assert_eq!(
        cell_ink(4, cell, true, Some(selection), &highlights, &matches),
        MATCH_FOREGROUND
    );
}

#[test]
fn unchanged_rows_reuse_cached_spans_across_snapshots() {
    let palette = TerminalPalette::default();
    let model = model(40, 6);
    model.write(b"error one\r\nwarning two\r\nall good\r\n");
    let mut overlay = overlay(policy(vec![
        keyword("error", "red"),
        keyword("warning", "yellow"),
    ]));
    let first = overlay.visible(&model.snapshot());
    let cold = overlay.stats();
    assert!(cold.line_misses > 0);

    // A second copy has a new version but the same cells, so every group
    // must come from the content cache without a regex running again.
    let second = overlay.visible(&model.snapshot());
    let warm = overlay.stats();
    assert_eq!(warm.line_misses, cold.line_misses);
    assert!(warm.line_hits > cold.line_hits);
    assert_eq!(*first, *second);
    // Groups after the first row keep their absolute row when copied back.
    assert_eq!(second.row(0), [span(0, 5, Some(palette.red))]);
    assert_eq!(second.row(1), [span(0, 7, Some(palette.yellow))]);
    assert!(second.row(2).is_empty());
}

#[test]
fn a_repeated_snapshot_is_answered_from_the_snapshot_cache() {
    let model = model(20, 4);
    model.write(b"error\r\n");
    let mut overlay = overlay(policy(vec![keyword("error", "red")]));
    let snapshot = model.snapshot();
    let first = overlay.visible(&snapshot);
    let matches = overlay.stats().line_misses;
    let second = overlay.visible(&snapshot);

    assert!(Arc::ptr_eq(&first, &second));
    assert_eq!(overlay.stats().snapshot_hits, 1);
    assert_eq!(overlay.stats().line_misses, matches);
}

#[test]
fn a_disabled_overlay_allocates_nothing_and_caches_nothing() {
    let model = model(20, 4);
    model.write(b"error\r\n");
    let mut overlay = overlay(KeywordHighlightPolicy::default());
    let snapshot = model.snapshot();
    let first = overlay.visible(&snapshot);

    assert!(first.is_empty());
    assert!(Arc::ptr_eq(&first, &overlay.visible(&snapshot)));
    let stats = overlay.stats();
    assert_eq!(
        stats.snapshot_hits, 0,
        "the fast path never reaches the cache"
    );
    assert_eq!(stats.line_misses, 0);
    assert_eq!(overlay.cached_lines(), 0);
}

#[test]
fn the_line_cache_stays_bounded() {
    let model = model(20, 3);
    let mut overlay = overlay(policy(vec![keyword("error", "red")]));
    for index in 0..(super::highlight::MAX_CACHED_LINES + 64) {
        model.write(format!("error line-{index}\r\n").as_bytes());
        let _ = overlay.visible(&model.snapshot());
    }
    assert!(overlay.cached_lines() <= super::highlight::MAX_CACHED_LINES);
}

#[test]
fn the_palette_map_covers_all_sixteen_ansi_names() {
    let palette = TerminalPalette::default();
    let map = palette_to_highlight_palette(&palette);

    assert_eq!(map.len(), 16);
    assert_eq!(map.get("black"), Some(&palette.black.to_hex()));
    assert_eq!(map.get("red"), Some(&palette.red.to_hex()));
    assert_eq!(map.get("brightWhite"), Some(&palette.bright_white.to_hex()));
}

#[test]
fn hex_colors_parse_the_compiled_forms() {
    assert_eq!(parse_hex_rgba("#123456"), Some(Rgba::rgb(0x12, 0x34, 0x56)));
    assert_eq!(parse_hex_rgba("#abc"), Some(Rgba::rgb(0xaa, 0xbb, 0xcc)));
    assert_eq!(
        parse_hex_rgba("#11223344"),
        Some(Rgba::new(0x11, 0x22, 0x33, 0x44))
    );
    assert_eq!(parse_hex_rgba("red"), None);
    assert_eq!(parse_hex_rgba("#12345"), None);
}

#[test]
fn the_builtin_rules_keep_a_full_screen_inside_the_frame_budget() {
    let model = model(120, 40);
    let lines = [
        "2024-05-01T10:00:01Z INFO  request 10.0.0.17:443 completed in 12ms\r\n",
        "2024-05-01T10:00:02Z WARN  retry after timeout for 10.0.0.18:443\r\n",
        "2024-05-01T10:00:03Z ERROR connection refused by 2001:db8::1 port 22\r\n",
        "2024-05-01T10:00:04Z INFO  cache hit ratio 0.98 at 3f:2a:1b:4c:5d:6e\r\n",
        "2024-05-01T10:00:05Z DEBUG worker 7 successfully flushed its queue\r\n",
        "2024-05-01T10:00:06Z INFO  deprecated flag passed to worker 12\r\n",
    ];
    for _ in 0..40 {
        for line in lines {
            model.write(line.as_bytes());
        }
    }

    let mut overlay = overlay(KeywordHighlightPolicy {
        set: Some(builtin_highlight_set()),
        alternate_screen: false,
    });
    let rounds = 5;
    let started = Instant::now();
    for _ in 0..rounds {
        model.write(b"2024-05-01T10:00:07Z INFO  next line scrolls the screen\r\n");
        let visible = overlay.visible(&model.snapshot());
        assert!(!visible.is_empty(), "log lines match the built-in rules");
    }
    let per_frame = started.elapsed() / rounds;
    // A streaming terminal scrolls every visible row per frame, which is the
    // worst case for the group cache, so the whole 120x40 screen has to stay
    // inside one 60 Hz frame.
    assert!(
        per_frame < Duration::from_millis(16),
        "a full screen took {per_frame:?} per frame"
    );
}

#[gpui_kit::test]
fn changing_the_rules_requests_one_redraw(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let rules = policy(vec![keyword("error", "red")]);
    h.update(cx, |view, _, cx| {
        let before = view.stats().redraw_requests;
        view.set_keyword_highlight(rules.clone(), cx);
        assert_eq!(view.stats().redraw_requests, before + 1);
        // The same policy is not installed twice, so no second frame is asked
        // for and the compiled rules and their cache survive.
        view.set_keyword_highlight(rules, cx);
        assert_eq!(view.stats().redraw_requests, before + 1);
    });
}

#[gpui_kit::test]
fn installing_rules_makes_the_frame_match_the_visible_rows(cx: &mut TestAppContext) {
    let h = Harness::with_view_config(
        cx,
        TerminalViewConfig {
            keyword_highlight: policy(vec![keyword("error", "red")]),
            ..TerminalViewConfig::default()
        },
    );
    let before = h
        .view
        .read_with(cx, |view, _| view.keyword_highlight.stats());
    h.output(cx, b"error\r\n");
    let after = h
        .view
        .read_with(cx, |view, _| view.keyword_highlight.stats());

    assert!(
        after.line_misses > before.line_misses,
        "the prepared frame matched the changed row"
    );
}

#[gpui_kit::test]
fn a_palette_change_recompiles_the_rule_colors(cx: &mut TestAppContext) {
    let h = Harness::with_view_config(
        cx,
        TerminalViewConfig {
            keyword_highlight: policy(vec![keyword("error", "red")]),
            ..TerminalViewConfig::default()
        },
    );
    h.output(cx, b"error\r\n");

    let old = h.view.read_with(cx, |view, _| view.palette().red);
    let foreground = h.update(cx, |view, _, _| {
        let snapshot = h.terminal.snapshot();
        view.keyword_highlight
            .visible(&snapshot)
            .row(0)
            .first()
            .and_then(|span| span.foreground)
    });
    assert_eq!(foreground, Some(old));

    let new_red = Rgba::rgb(0x01, 0x02, 0x03);
    h.update(cx, |view, _, cx| {
        let mut palette = view.palette().clone();
        palette.red = new_red;
        view.set_palette(palette, cx);
    });
    let foreground = h.update(cx, |view, _, _| {
        let snapshot = h.terminal.snapshot();
        view.keyword_highlight
            .visible(&snapshot)
            .row(0)
            .first()
            .and_then(|span| span.foreground)
    });
    assert_eq!(foreground, Some(new_red));
}
