//! Behaviour tests for OSC 8 links and auto-detected URLs.
//!
//! The URL rules come from the hint scanner, so the cases here mirror
//! `hint/tests.rs`: trimmed trailing punctuation, balanced brackets and a URL
//! that wraps. The unsafe-scheme cases are tTerm's own: a click must never
//! hand `javascript:` or `file:` to the operating system, even when the
//! program prints one as an OSC 8 hyperlink.

use crate::grid::{CellSize, GridPoint, GridRange, GridSize};
use crate::hint::{HintKind, find_hints};
use crate::link::{LinkKind, TerminalLink, is_safe_link_uri, link_at};
use crate::snapshot::Snapshot;
use crate::terminal::{Config, Scroll, Terminal};

fn model(columns: usize, lines: usize) -> Terminal {
    Terminal::new(
        Config::default(),
        GridSize::new(columns, lines),
        CellSize::new(8, 16),
    )
}

fn snapshot(text: &str, columns: usize, lines: usize) -> Snapshot {
    let model = model(columns, lines);
    model.write(text.as_bytes());
    model.snapshot()
}

/// An OSC 8 hyperlink around `text`, which is how programs set a link.
fn osc8(uri: &str, text: &str) -> String {
    format!("\x1b]8;;{uri}\x1b\\{text}\x1b]8;;\x1b\\")
}

fn at(frame: &Snapshot, line: i32, column: usize) -> Option<TerminalLink> {
    link_at(frame, GridPoint::new(line, column))
}

#[test]
fn an_osc8_link_covers_its_cells() {
    let frame = snapshot(&osc8("https://example.com/page", "click me"), 40, 3);
    let link = at(&frame, 0, 3).expect("a link under the pointer");
    assert_eq!(link.kind, LinkKind::Osc8);
    assert_eq!(link.uri, "https://example.com/page");
    assert_eq!(
        link.range,
        GridRange::new(GridPoint::new(0, 0), GridPoint::new(0, 7))
    );
    // The first cell after the label is not part of the link.
    assert_eq!(at(&frame, 0, 8), None);
}

#[test]
fn an_osc8_link_crosses_a_soft_wrap() {
    // Ten columns put "wrapped-li" on row 0 and "nk" on row 1.
    let frame = snapshot(&osc8("https://example.com/all", "wrapped-link"), 10, 4);
    let expected = GridRange::new(GridPoint::new(0, 0), GridPoint::new(1, 1));
    for column in [0, 5, 9] {
        assert_eq!(at(&frame, 0, column).map(|link| link.range), Some(expected));
    }
    assert_eq!(at(&frame, 1, 0).map(|link| link.range), Some(expected));
    assert_eq!(at(&frame, 1, 1).map(|link| link.range), Some(expected));
    assert_eq!(at(&frame, 1, 2), None);
}

#[test]
fn an_osc8_link_wins_over_the_url_it_prints() {
    let frame = snapshot(
        &osc8("https://example.com/target", "https://example.com/label"),
        60,
        3,
    );
    let link = at(&frame, 0, 3).expect("a link under the pointer");
    assert_eq!(link.kind, LinkKind::Osc8);
    assert_eq!(link.uri, "https://example.com/target");
    assert_eq!(link.range.end, GridPoint::new(0, 24));
}

#[test]
fn an_unsafe_osc8_uri_is_refused_without_falling_back() {
    // The label is a safe URL, so a fallback would open someone else's page.
    for uri in [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "data:text/html,<b>hi</b>",
        "vbscript:msgbox(1)",
        "ftp://example.com/x",
        "ssh:git@example.com",
    ] {
        let frame = snapshot(&osc8(uri, "https://example.com/inside"), 60, 3);
        assert_eq!(at(&frame, 0, 2), None, "opened {uri}");
    }
}

#[test]
fn safe_link_uris_are_the_three_schemes() {
    for uri in [
        "http://example.com",
        "https://example.com/a?b=c#d",
        "HTTPS://Example.COM",
        "http://127.0.0.1:8080/x",
        "mailto:user@example.com",
        "MAILTO:user@example.com",
    ] {
        assert!(is_safe_link_uri(uri), "refused {uri}");
    }
}

#[test]
fn unsafe_link_uris_are_refused() {
    for uri in [
        "",
        " https://example.com",
        "https://example.com ",
        "\thttps://example.com",
        "https://",
        "http://",
        "http:// ",
        "http:///path",
        "http://?q",
        "mailto:",
        "javascript:alert(1)",
        "file:///etc/passwd",
        "data:text/html,<b>x</b>",
        "vbscript:msgbox(1)",
        "cmd:calc",
        "ssh:git@example.com",
        "ftp://example.com/x",
        "-https://example.com",
        "https://exa\u{1}mple.com",
        "https://example.com/a b",
        "https://example.com/a\nb",
    ] {
        assert!(!is_safe_link_uri(uri), "opened {uri:?}");
    }
}

#[test]
fn auto_detected_urls_become_links() {
    for (text, uri) in [
        ("http://example.com", "http://example.com"),
        ("https://example.com/path", "https://example.com/path"),
        ("HTTPS://example.com/upper", "HTTPS://example.com/upper"),
        ("mailto:user@example.com", "mailto:user@example.com"),
        ("MAILTO:user@example.com", "MAILTO:user@example.com"),
    ] {
        let frame = snapshot(text, 60, 3);
        let link = at(&frame, 0, 2).unwrap_or_else(|| panic!("no link in {text}"));
        assert_eq!(link.kind, LinkKind::Url, "{text}");
        assert_eq!(link.uri, uri, "{text}");
        assert_eq!(link.range.start, GridPoint::new(0, 0), "{text}");
        assert_eq!(
            link.range.end,
            GridPoint::new(0, text.chars().count() - 1),
            "{text}"
        );
    }
}

#[test]
fn trailing_punctuation_and_brackets_are_trimmed() {
    // Wikipedia's Rust article, whose URL ends with a balanced bracket pair.
    let wikipedia = "https://en.wikipedia.org/wiki/Rust_(programming_language)";
    let frame = snapshot(wikipedia, 100, 3);
    assert_eq!(
        at(&frame, 0, 4).map(|link| link.uri),
        Some(wikipedia.to_string())
    );

    let frame = snapshot("see https://example.com/path).", 80, 3);
    assert_eq!(
        at(&frame, 0, 6).map(|link| link.uri),
        Some("https://example.com/path".to_string())
    );

    let frame = snapshot("https://example.com/x, next", 80, 3);
    assert_eq!(
        at(&frame, 0, 6).map(|link| link.uri),
        Some("https://example.com/x".to_string())
    );
}

#[test]
fn only_safe_schemes_open_from_the_text() {
    for text in [
        "ftp://example.com/file",
        "file:///etc/passwd",
        "ssh:git@example.com:repo",
    ] {
        let frame = snapshot(text, 80, 3);
        assert_eq!(at(&frame, 0, 1), None, "opened {text}");
        // The hint scanner keeps Alacritty's schemes, because a user may
        // still want to copy one.
        assert!(
            find_hints(&frame)
                .iter()
                .any(|hint| hint.kind == HintKind::Url),
            "the hint scanner lost {text}"
        );
    }
}

#[test]
fn a_wide_character_in_a_link_covers_its_placeholder() {
    // Two wide characters take four columns: a glyph and a placeholder each.
    let frame = snapshot(&osc8("https://example.com/wide", "你好"), 40, 3);
    let expected = GridRange::new(GridPoint::new(0, 0), GridPoint::new(0, 3));
    for column in 0..=3 {
        let link = at(&frame, 0, column).unwrap_or_else(|| panic!("no link at column {column}"));
        assert_eq!(link.range, expected, "column {column}");
        assert_eq!(link.kind, LinkKind::Osc8, "column {column}");
    }
    assert_eq!(at(&frame, 0, 4), None);
}

#[test]
fn a_url_with_a_wide_character_covers_its_placeholder() {
    // "https://" is eight columns, then each CJK character takes a glyph and
    // a placeholder column.
    let url = "https://例子.example";
    let frame = snapshot(url, 40, 3);
    let expected = GridRange::new(GridPoint::new(0, 0), GridPoint::new(0, 19));
    for column in [0, 8, 9, 10, 11, 19] {
        let link = at(&frame, 0, column).unwrap_or_else(|| panic!("no link at column {column}"));
        assert_eq!(link.kind, LinkKind::Url, "column {column}");
        assert_eq!(link.uri, url, "column {column}");
        assert_eq!(link.range, expected, "column {column}");
    }
}

#[test]
fn a_link_in_the_scrollback_is_found() {
    let model = model(20, 3);
    model.write(b"https://a.test\r\nb\r\nc\r\nd\r\ne");
    model.scroll(Scroll::Top);
    let frame = model.snapshot();
    assert!(frame.display_offset() > 0);
    let line = frame.grid_line(0).expect("row 0 is visible");
    assert!(line < 0, "expected a scrollback line, got {line}");

    let link = at(&frame, line, 2).expect("the link scrolled back");
    assert_eq!(link.uri, "https://a.test");
    assert_eq!(link.range.start, GridPoint::new(line, 0));
    assert_eq!(link.range.end, GridPoint::new(line, 13));
}

#[test]
fn a_url_does_not_cross_a_newline() {
    let frame = snapshot("https://example.com\r\nhttps://other.example", 40, 4);
    let first = at(&frame, 0, 2).expect("the first line's link");
    assert_eq!(first.uri, "https://example.com");
    assert_eq!(first.range.start, GridPoint::new(0, 0));
    assert_eq!(first.range.end, GridPoint::new(0, 18));

    let second = at(&frame, 1, 2).expect("the second line's link");
    assert_eq!(second.uri, "https://other.example");
    assert_eq!(second.range.start, GridPoint::new(1, 0));
}

#[test]
fn a_wrapped_url_is_found_from_either_row() {
    let url = "https://example.com/very/long/path";
    let columns = 20;
    let frame = snapshot(url, columns, 4);
    let second_row = url.len() - columns;
    let expected = GridRange::new(GridPoint::new(0, 0), GridPoint::new(1, second_row - 1));
    for point in [
        GridPoint::new(0, 2),
        GridPoint::new(0, columns - 1),
        GridPoint::new(1, 0),
        GridPoint::new(1, second_row - 1),
    ] {
        let link = link_at(&frame, point).unwrap_or_else(|| panic!("no link at {point:?}"));
        assert_eq!(link.range, expected, "{point:?}");
        assert_eq!(link.uri, url, "{point:?}");
    }
    assert_eq!(link_at(&frame, GridPoint::new(1, second_row)), None);
}

#[test]
fn a_point_outside_the_frame_has_no_link() {
    let frame = snapshot("https://example.com", 20, 2);
    assert_eq!(link_at(&frame, GridPoint::new(0, 20)), None);
    assert_eq!(link_at(&frame, GridPoint::new(2, 0)), None);
    assert_eq!(link_at(&frame, GridPoint::new(-1, 0)), None);
}
