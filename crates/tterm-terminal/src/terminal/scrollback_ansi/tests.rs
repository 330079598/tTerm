use crate::color::{Color, NamedColor};
use crate::grid::{CellSize, GridSize};
use crate::terminal::{Config, Scroll, Terminal};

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

/// What the previous plain-text snapshot produced before this format existed.
fn legacy_text(terminal: &Terminal) -> String {
    terminal
        .buffer_text()
        .replace('\t', " ")
        .replace('\n', "\r\n")
}

#[test]
fn unstyled_text_keeps_the_legacy_snapshot_bytes() {
    let cases: &[(usize, usize, &[&str])] = &[
        (20, 4, &[]),
        (20, 4, &["plain\r\n"]),
        (20, 4, &["one\r\n\r\nthree\r\n"]),
        (20, 4, &["trailing   \r\n"]),
        (20, 4, &["name\t中文\tend\r\n"]),
        (16, 8, &["wrap-abcdefghijklmnop\r\n"]),
        (20, 4, &["e\u{301} and 中文\r\n"]),
    ];
    for &(columns, lines, writes) in cases {
        let terminal = model(columns, lines);
        for write in writes {
            terminal.write(write.as_bytes());
        }
        assert_eq!(
            terminal.scrollback_snapshot_ansi(),
            legacy_text(&terminal),
            "writes {writes:?}"
        );
    }
}

#[test]
fn retained_scrollback_and_visible_screen_are_both_exported() {
    let terminal = model(10, 2);
    for line in ["first", "second", "third", "fourth"] {
        terminal.write(format!("{line}\r\n").as_bytes());
    }

    assert_eq!(
        terminal.scrollback_snapshot_ansi(),
        "first\r\nsecond\r\nthird\r\nfourth\r\n"
    );
}

#[test]
fn exported_styles_and_scrollback_restore_into_the_legacy_parser() {
    let source = model(20, 3);
    source.write(b"\x1b[1;31mred\x1b[0m \x1b[44mblue bg\x1b[0m\r\n");
    source.write(b"\x1b[2;32mdim green\x1b[0m \x1b[7;33;45minverse\x1b[0m\r\n");
    source.write(b"plain\r\n");
    for index in 0..4 {
        source.write(format!("tail{index}\r\n").as_bytes());
    }
    let exported = source.scrollback_snapshot_ansi();
    assert!(exported.contains("\x1b[1;31m"));
    assert!(exported.contains("\x1b[2;32m"));
    assert!(exported.contains("\x1b[7;33;45m"));

    let replayed = model(20, 3);
    replayed.restore_legacy_history(&exported, "banner");

    let source_text = source.buffer_text();
    let replayed_text = replayed.buffer_text();
    assert!(replayed_text.starts_with(&source_text));

    source.scroll(Scroll::Top);
    replayed.scroll(Scroll::Top);
    let source_top = source.snapshot();
    let replayed_top = replayed.snapshot();
    for line in 0..3 {
        assert_eq!(
            source_top.row(line),
            replayed_top.row(line),
            "scrollback line {line}"
        );
    }
}

#[test]
fn default_text_after_a_style_and_a_line_end_reset_are_unstyled() {
    let source = model(20, 3);
    source.write(b"\x1b[31mred\x1b[0m plain\r\n\x1b[1;44mblock   \x1b[0m\r\n");

    let exported = source.scrollback_snapshot_ansi();
    assert_eq!(
        exported,
        "\x1b[31mred\x1b[0m plain\r\n\x1b[1;44mblock   \x1b[0m\r\n"
    );

    let replayed = model(20, 3);
    replayed.restore_legacy_history(&exported, "banner");
    source.scroll(Scroll::Top);
    replayed.scroll(Scroll::Top);
    let source_snapshot = source.snapshot();
    let replayed_snapshot = replayed.snapshot();
    assert_eq!(source_snapshot.row(0), replayed_snapshot.row(0));
    assert_eq!(source_snapshot.row(1), replayed_snapshot.row(1));

    let first = replayed_snapshot.row(0).expect("first row");
    assert_eq!(
        first.cell(4).map(|cell| cell.foreground),
        Some(Color::Named(NamedColor::Foreground))
    );

    let second = replayed_snapshot.row(1).expect("second row");
    for column in 5..8 {
        let cell = second.cell(column).expect("trailing background space");
        assert_eq!(cell.ch, ' ');
        assert_eq!(cell.background, Color::Named(NamedColor::Blue));
    }
}

#[test]
fn named_bright_indexed_and_rgb_colors_round_trip_through_restore() {
    let source = model(40, 8);
    source.write(b"\x1b[31mred\x1b[0m \x1b[91mbright red\x1b[0m \x1b[44mblue bg\x1b[0m \x1b[104mbright blue bg\x1b[0m\r\n");
    source.write(b"\x1b[38;5;196mindexed\x1b[0m \x1b[48;5;24mindexed bg\x1b[0m\r\n");
    source.write(b"\x1b[38;2;12;34;56mrgb\x1b[0m \x1b[48;2;65;43;21mrgb bg\x1b[0m\r\n");

    let exported = source.scrollback_snapshot_ansi();
    assert!(exported.contains("\x1b[91m"));
    assert!(exported.contains("\x1b[44m"));
    assert!(exported.contains("\x1b[104m"));
    assert!(exported.contains("\x1b[38;5;196m"));
    assert!(exported.contains("\x1b[48;5;24m"));
    assert!(exported.contains("\x1b[38;2;12;34;56m"));
    assert!(exported.contains("\x1b[48;2;65;43;21m"));

    let replayed = model(40, 8);
    replayed.restore_legacy_history(&exported, "banner");
    let source_snapshot = source.snapshot();
    let replayed_snapshot = replayed.snapshot();
    for line in 0..3 {
        assert_eq!(
            source_snapshot.row(line),
            replayed_snapshot.row(line),
            "color line {line}"
        );
    }
}

#[test]
fn wide_characters_combining_marks_tabs_and_wraps_keep_their_columns() {
    let source = model(16, 8);
    source.write(b"start\r\nname\t\xe4\xb8\xad\tend\r\nwrap-abcdefghijklmnop\r\ne\xcc\x81\r\n");

    let exported = source.scrollback_snapshot_ansi();
    assert_eq!(
        exported,
        "start\r\nname    中     end\r\nwrap-abcdefghijklmnop\r\ne\u{301}\r\n"
    );

    let replayed = model(16, 8);
    replayed.restore_legacy_history(&exported, "banner");
    assert!(
        replayed
            .buffer_text()
            .starts_with("start\nname    中     end\nwrap-abcdefghijklmnop\ne\u{301}\n")
    );
}

#[test]
fn an_active_alternate_screen_exports_nothing() {
    let terminal = model(20, 4);
    terminal.write(b"primary\r\n");
    terminal.write(b"\x1b[?1049h\x1b[H\x1b[2Jalternate");
    assert_eq!(terminal.scrollback_snapshot_ansi(), "");

    terminal.write(b"\x1b[?1049l");
    assert_eq!(terminal.scrollback_snapshot_ansi(), "primary\r\n");
}
