//! Headless compatibility regressions for P2-24.
//!
//! Every test drives `tterm_terminal`'s public model the way a session's
//! parse thread and the drawing layer do: bytes in, immutable frames out. The
//! suite grows the P0-11 replay fixtures with what a fixture cannot express
//! directly — `Attributes::wide` on the cell after the glyph, the `GridSize`
//! floors, the mode bits — and keeps the P0-15 findings, the U1 Unicode
//! decision and the two prototype-over-Tauri advantages as regressions.
//!
//! Tests whose expectations are labelled *pinned* describe the behaviour of the
//! pinned Alacritty 0.26.0 / vte 0.15.0, which differs from xterm.js or from the
//! VT specification. They are meant to fail once upstream changes, so a fix
//! arrives with an explicit review of what users see instead of a silent
//! change. Never update one of these expectations without reading the linked
//! report item.

use tterm_terminal::cell::{Cell, Underline};
use tterm_terminal::color::{Color, NamedColor, Rgb};
use tterm_terminal::grid::{CellSize, GridSize};
use tterm_terminal::mode::Modes;
use tterm_terminal::snapshot::Snapshot;
use tterm_terminal::terminal::{Config, Terminal};

/// The cell size the replay fixtures assume; the model only stores it.
const CELL: CellSize = CellSize::new(8, 19);

/// A model with the fixture scrollback capacity, so history-sensitive tests
/// agree with `tests/replay.rs`.
fn model(columns: usize, lines: usize) -> Terminal {
    Terminal::new(
        Config {
            scrollback: 12,
            ..Config::default()
        },
        GridSize::new(columns, lines),
        CELL,
    )
}

/// The cell at a visible row and column.
fn cell(frame: &Snapshot, line: usize, column: usize) -> &Cell {
    &frame.rows()[line].cells()[column]
}

/// The cursor as the `(line, column)` pair the fixture sidecars record.
fn cursor(frame: &Snapshot) -> (i32, usize) {
    (frame.cursor().point.line, frame.cursor().point.column)
}

/// The text a reader sees: combining marks follow their base, and a wide
/// glyph's spacer column is skipped. Trailing blanks are trimmed.
fn row_text(frame: &Snapshot, line: usize) -> String {
    let mut text = String::new();
    for cell in frame.rows()[line].cells() {
        if cell.attributes.wide_spacer {
            continue;
        }
        text.push(cell.ch);
        if let Some(marks) = &cell.zerowidth {
            text.extend(marks);
        }
    }
    text.trim_end().to_string()
}

/// Whether the row continues on the next one without a newline (DECAWM).
fn soft_wrapped(frame: &Snapshot, line: usize) -> bool {
    frame.rows()[line]
        .cells()
        .last()
        .is_some_and(|cell| cell.attributes.wrapline)
}

/// The zero-width marks stored with the cell's base character.
///
/// An underline color alone also gives Alacritty a cell extra, whose zero-width
/// list is then empty; an empty list therefore means "no mark", not "unknown".
fn combining(frame: &Snapshot, line: usize, column: usize) -> Vec<char> {
    cell(frame, line, column)
        .zerowidth
        .clone()
        .unwrap_or_default()
}

/// The OSC 8 identifier and URI of a cell, when it has a hyperlink.
fn link(frame: &Snapshot, line: usize, column: usize) -> Option<(String, String)> {
    cell(frame, line, column)
        .hyperlink
        .as_ref()
        .map(|link| (link.id().to_string(), link.uri().to_string()))
}

/// Whether every visible cell is a blank with no glyph and no marks.
fn blank(frame: &Snapshot) -> bool {
    frame
        .rows()
        .iter()
        .all(|row| row.cells().iter().all(Cell::is_blank))
}

// ---------------------------------------------------------------------------
// Unicode width, combining marks and the U1 decision
// ---------------------------------------------------------------------------

/// The exact lines of the `unicode` replay fixture, one line per width class.
const UNICODE_LINES: [&str; 9] = [
    "CJK: 中文，Ａ|",
    "Comb: e\u{301} a\u{308}|",
    "Jamo: \u{1112}\u{1161}\u{11ab}|",
    "Emoji: 😀|",
    "VS16: ❤️|",
    "ZWJ: 👩‍💻|",
    "Skin: 👍🏽|",
    "Flag: 🇨🇳|",
    "New: 🫠|",
];

#[test]
fn unicode_width_combining_and_u1_unicode17_lock() {
    let terminal = model(20, 12);
    terminal.write(UNICODE_LINES.join("\r\n").as_bytes());
    let frame = terminal.snapshot();

    // Skipping wide spacers makes each row read back as the bytes that were
    // written, so any width mistake shows up as shifted or split text.
    for (line, expected) in UNICODE_LINES.iter().enumerate() {
        assert_eq!(row_text(&frame, line), *expected, "line {line}");
    }

    // CJK and fullwidth Latin are two cells each: the glyph and its spacer.
    for (column, glyph) in [(5, '中'), (7, '文'), (9, '，'), (11, 'Ａ')] {
        assert_eq!(cell(&frame, 0, column).ch, glyph);
        assert!(cell(&frame, 0, column).attributes.wide, "wide {glyph}");
        assert!(
            cell(&frame, 0, column + 1).attributes.wide_spacer,
            "spacer after {glyph}"
        );
    }
    assert_eq!(cell(&frame, 0, 13).ch, '|');

    // A combining mark keeps one base cell; it does not take a column.
    assert_eq!(combining(&frame, 1, 6), vec!['\u{301}']);
    assert_eq!(cell(&frame, 1, 7).ch, ' ');
    assert_eq!(combining(&frame, 1, 8), vec!['\u{308}']);
    assert_eq!(cell(&frame, 1, 9).ch, '|');

    // Hangul Jamo: the leading consonant is wide and both the medial vowel and
    // the final consonant stay in its zero-width list, so the syllable is one
    // cell pair and the row reads as 한.
    assert_eq!(cell(&frame, 2, 6).ch, '\u{1112}');
    assert!(cell(&frame, 2, 6).attributes.wide);
    assert_eq!(combining(&frame, 2, 6), vec!['\u{1161}', '\u{11ab}']);
    assert!(cell(&frame, 2, 7).attributes.wide_spacer);
    assert_eq!(cell(&frame, 2, 8).ch, '|');

    // A single-codepoint emoji is a wide glyph.
    assert_eq!(cell(&frame, 3, 7).ch, '😀');
    assert!(cell(&frame, 3, 7).attributes.wide);
    assert!(cell(&frame, 3, 8).attributes.wide_spacer);
    assert_eq!(cell(&frame, 3, 9).ch, '|');

    // U+2764 is one cell wide and U+FE0F is its zero-width variation selector,
    // so the emoji-presentation heart still occupies a single column.
    assert_eq!(cell(&frame, 4, 6).ch, '\u{2764}');
    assert!(!cell(&frame, 4, 6).attributes.wide);
    assert_eq!(combining(&frame, 4, 6), vec!['\u{fe0f}']);
    assert_eq!(cell(&frame, 4, 7).ch, '|');

    // ZWJ sequences are not composed by the model: the joiner is zero width on
    // the first glyph and the second glyph takes its own wide pair.
    assert_eq!(cell(&frame, 5, 5).ch, '👩');
    assert!(cell(&frame, 5, 5).attributes.wide);
    assert_eq!(combining(&frame, 5, 5), vec!['\u{200d}']);
    assert_eq!(cell(&frame, 5, 7).ch, '💻');
    assert!(cell(&frame, 5, 7).attributes.wide);
    assert!(cell(&frame, 5, 8).attributes.wide_spacer);
    assert_eq!(cell(&frame, 5, 9).ch, '|');

    // The skin-tone modifier is a wide glyph of its own, so the sequence takes
    // four columns, not two.
    assert_eq!(cell(&frame, 6, 6).ch, '👍');
    assert_eq!(cell(&frame, 6, 8).ch, '🏽');
    assert!(cell(&frame, 6, 8).attributes.wide);
    assert_eq!(cell(&frame, 6, 10).ch, '|');

    // Regional indicators carry no East Asian width, so a flag is two
    // one-column cells and both glyphs are present for the font to combine.
    assert_eq!(cell(&frame, 7, 6).ch, '🇨');
    assert_eq!(cell(&frame, 7, 7).ch, '🇳');
    assert!(!cell(&frame, 7, 6).attributes.wide);
    assert!(!cell(&frame, 7, 7).attributes.wide_spacer);
    assert_eq!(cell(&frame, 7, 8).ch, '|');

    // U1 decision: the model keeps Alacritty's `unicode-width 0.2.2` tables,
    // which are Unicode 17, so U+1FAE0 (🫠) is two cells wide. xterm.js with the
    // Unicode 11 addon treats it as one cell; P0-11 recorded that as the only
    // difference in the `unicode` fixture. P2-24 keeps the newer tables: they
    // match the current standard and Alacritty, and downgrading would make the
    // model disagree with its own parser crate.
    let fresh = model(8, 2);
    fresh.write("🫠|".as_bytes());
    let frame = fresh.snapshot();
    assert_eq!(cell(&frame, 0, 0).ch, '\u{1fae0}');
    assert!(cell(&frame, 0, 0).attributes.wide);
    assert!(cell(&frame, 0, 1).attributes.wide_spacer);
    // The marker lands in the column after the pair, not on the spacer: that
    // is the whole visible consequence of the U1 choice.
    assert_eq!(cell(&frame, 0, 2).ch, '|');
    assert_eq!(cursor(&frame), (0, 3));
}

// ---------------------------------------------------------------------------
// Alternate screen
// ---------------------------------------------------------------------------

#[test]
fn alternate_screen_1049_and_47_preserve_and_restore_main_screen() {
    let terminal = model(16, 4);
    terminal.write(b"main\r\nsecond\x1b[4;3Hmarker");
    let main = terminal.snapshot();
    assert_eq!(cursor(&main), (3, 8));

    terminal.write(b"\x1b[?1049h");
    let alternate = terminal.snapshot();
    assert!(alternate.modes().contains(Modes::ALT_SCREEN));
    assert!(blank(&alternate), "1049 enters an empty alternate screen");

    terminal.write(b"\x1b[2J\x1b[Halternate text");
    assert_eq!(row_text(&terminal.snapshot(), 0), "alternate text");

    terminal.write(b"\x1b[?1049l");
    let restored = terminal.snapshot();
    assert!(!restored.modes().contains(Modes::ALT_SCREEN));
    assert_eq!(restored.rows(), main.rows(), "main cells are restored");
    assert_eq!(restored.cursor(), main.cursor(), "the cursor is restored");

    // Output after the switch lands on the restored cursor, which proves the
    // saved position is live rather than only recorded.
    terminal.write(b"!");
    let edited = terminal.snapshot();
    assert_eq!(row_text(&edited, 3), "  marker!");
    assert_eq!(cursor(&edited), (3, 9));

    // Pinned: `?47h`/`?47l` are ignored. vte 0.15.0 exposes only 1049 as
    // `SwapScreenAndSetRestoreCursor`; 47 and 1047 are unknown private modes
    // and Alacritty 0.26.0 drops them, so no swap happens. xterm.js swaps on 47,
    // and the P2-24 card expected that; supporting it needs an upstream mode.
    // This test pins today's no-op, so adding 47 upstream fails here and
    // forces the review that the visible change deserves.
    let mode_47 = model(16, 4);
    mode_47.write(b"main\r\nsecond\x1b[4;3Hmarker");
    let before = mode_47.snapshot();
    mode_47.write(b"\x1b[?47h");
    let entered = mode_47.snapshot();
    assert!(!entered.modes().contains(Modes::ALT_SCREEN));
    assert_eq!(entered.rows(), before.rows());
    assert_eq!(entered.cursor(), before.cursor());
    mode_47.write(b"\x1b[?47l");
    let left = mode_47.snapshot();
    assert!(!left.modes().contains(Modes::ALT_SCREEN));
    assert_eq!(left.rows(), before.rows());
}

// ---------------------------------------------------------------------------
// Scrolling regions and the P0-15 differences
// ---------------------------------------------------------------------------

#[test]
fn decstbm_scroll_region_preserves_outside_lines() {
    let terminal = model(12, 8);
    terminal.write(b"header\r\n");
    terminal.write(b"\x1b[2;1Hregion-1\r\nregion-2\r\nregion-3");
    terminal.write(b"\x1b[8;1Hfooter");

    // Rows 2..5 (one-based) scroll; the header and footer stay put.
    terminal.write(b"\x1b[2;5r\x1b[5;1H\r\n\r\n");
    let scrolled = terminal.snapshot();
    assert_eq!(row_text(&scrolled, 0), "header");
    assert_eq!(row_text(&scrolled, 7), "footer");
    assert_eq!(row_text(&scrolled, 1), "region-3", "region lines moved up");
    for line in 2..=4 {
        assert_eq!(
            row_text(&scrolled, line),
            "",
            "line {line} is scrolled blank"
        );
    }

    // `CSI r` restores the full-screen region and homes the cursor, so the
    // next line feeds scroll the header out of the viewport.
    terminal.write(b"\x1b[r");
    assert_eq!(cursor(&terminal.snapshot()), (0, 0));
    terminal.write(b"\x1b[8;1H\r\n\r\n");
    let full = terminal.snapshot();
    assert!(
        (0..full.line_count()).all(|line| row_text(&full, line) != "header"),
        "the reset region scrolls the header into the history"
    );
    assert_eq!(row_text(&full, 5), "footer");
    assert!(
        (0..full.line_count()).all(|line| row_text(&full, line) != "region-3"),
        "the region lines scroll too once the region covers the screen"
    );
    // The two evicted rows are the header and the region line above it.
    assert_eq!(full.history_size(), 2);
}

#[test]
fn d1_cuu_and_cud_cross_scroll_region_margins_pinned() {
    // The exact bytes of the `margin-motion` fixture, whose reviewed
    // `.diff` records these five differences against xterm.js.
    let terminal = model(40, 8);
    terminal.write(b"\x1b[3;5r\x1b[5;5H\x1b[24AX\x1b[3;10H\x1b[24BY");
    let frame = terminal.snapshot();

    // Pinned (P0-15 D1): with the region on rows 3..5, CUU from its bottom row
    // puts X on the first screen row and CUD from its top row puts Y on the
    // last one. Alacritty's `move_up`/`move_down` call `goto`, which without
    // origin mode clamps to the screen, not to the DECSTBM margins. xterm.js
    // and the VT specification clamp to the region, so X would be at row 3 and
    // Y at row 5. The card keeps the current Alacritty behaviour as the
    // reviewed expectation; a fix upstream must break these assertions so the
    // margin change is reviewed instead of silently accepted.
    assert_eq!(cell(&frame, 0, 4).ch, 'X');
    assert_eq!(
        cell(&frame, 2, 4).ch,
        ' ',
        "X is not clamped to the region top"
    );
    assert_eq!(cell(&frame, 7, 9).ch, 'Y');
    assert_eq!(
        cell(&frame, 4, 9).ch,
        ' ',
        "Y is not clamped to the region bottom"
    );
    assert_eq!(cursor(&frame), (7, 10));
}

#[test]
fn d2_uk_charset_and_dec_special_graphics_pinned() {
    let terminal = model(20, 4);
    terminal.write(b"UK: \x1b(A#\x1b(B\r\nDEC: \x1b(0lqk\x1b(B\r\nlqk");
    let frame = terminal.snapshot();

    // Pinned (P0-15 D2): vte 0.15.0 has only `Ascii` and
    // `SpecialCharacterAndLineDrawing`, so `ESC ( A` selects ASCII and `#`
    // stays `#`. xterm.js maps the British set and draws `£`; adding that
    // mapping needs an upstream charset, and the exact `.diff` in
    // `charset-replies.diff` records the current value. A fix fails here.
    assert_eq!(cell(&frame, 0, 4).ch, '#');
    assert_eq!(row_text(&frame, 0), "UK: #");

    // DEC special graphics is supported and maps the box-drawing characters.
    assert_eq!(row_text(&frame, 1), "DEC: ┌─┐");
    assert_eq!(cell(&frame, 1, 5).ch, '┌');
    assert_eq!(cell(&frame, 1, 6).ch, '─');
    assert_eq!(cell(&frame, 1, 7).ch, '┐');

    // `ESC ( B` restores ASCII, so the same three letters stay letters.
    assert_eq!(row_text(&frame, 2), "lqk");
}

// ---------------------------------------------------------------------------
// Colors and SGR attributes
// ---------------------------------------------------------------------------

#[test]
fn sgr_colors_attributes_and_underlines() {
    let terminal = model(20, 6);
    terminal.write(
        "\x1b[1mB\x1b[0;2mD\x1b[0;3mI\x1b[0;7mV\x1b[0;8mH\x1b[0;9mS\x1b[0m\r\n\
         \x1b[31;44mANSI\x1b[0m \x1b[38;5;196;48;5;24m256\x1b[0m\r\n\
         \x1b[38;2;12;34;56;48;2;65;43;21mRGB\x1b[0m\r\n\
         \x1b[4:1m1\x1b[4:2m2\x1b[4:3m3\x1b[4:4m4\x1b[4:5m5\x1b[0m\r\n\
         \x1b[4;58;2;123;45;67mUL\x1b[0m"
            .as_bytes(),
    );
    let frame = terminal.snapshot();

    // The six attributes SGR 1, 2, 3, 7, 8 and 9 set, each on its own cell.
    assert!(cell(&frame, 0, 0).attributes.bold);
    assert!(cell(&frame, 0, 1).attributes.dim);
    assert!(cell(&frame, 0, 2).attributes.italic);
    assert!(cell(&frame, 0, 3).attributes.inverse);
    assert!(cell(&frame, 0, 4).attributes.hidden);
    assert!(cell(&frame, 0, 5).attributes.strikeout);
    for column in 0..6 {
        assert_eq!(
            cell(&frame, 0, column).attributes.underline,
            Underline::None,
            "attribute {column} did not leak an underline"
        );
    }

    // Named ANSI colors stay semantic, so a theme can resolve them.
    assert_eq!(cell(&frame, 1, 0).foreground, Color::Named(NamedColor::Red));
    assert_eq!(
        cell(&frame, 1, 0).background,
        Color::Named(NamedColor::Blue)
    );
    // 256-color SGR keeps the palette index instead of resolving it.
    assert_eq!(cell(&frame, 1, 5).foreground, Color::Indexed(196));
    assert_eq!(cell(&frame, 1, 5).background, Color::Indexed(24));
    // 24-bit SGR keeps the exact channels.
    assert_eq!(
        cell(&frame, 2, 0).foreground,
        Color::Spec(Rgb {
            r: 12,
            g: 34,
            b: 56
        })
    );
    assert_eq!(
        cell(&frame, 2, 0).background,
        Color::Spec(Rgb {
            r: 65,
            g: 43,
            b: 21
        })
    );

    // SGR 4:1..4:5 select the five underline styles.
    let styles = [
        Underline::Single,
        Underline::Double,
        Underline::Curly,
        Underline::Dotted,
        Underline::Dashed,
    ];
    for (column, expected) in styles.into_iter().enumerate() {
        assert_eq!(cell(&frame, 3, column).attributes.underline, expected);
    }

    // SGR 58;2 sets an underline color independent of the text color.
    assert_eq!(cell(&frame, 4, 0).attributes.underline, Underline::Single);
    assert_eq!(
        cell(&frame, 4, 0).foreground,
        Color::Named(NamedColor::Foreground)
    );
    assert_eq!(
        cell(&frame, 4, 0).underline_color,
        Some(Color::Spec(Rgb {
            r: 123,
            g: 45,
            b: 67
        }))
    );
}

// ---------------------------------------------------------------------------
// Wrapping, reflow and the GridSize floors
// ---------------------------------------------------------------------------

#[test]
fn autowrap_reflow_cjk_margin_and_grid_clamp() {
    const DIGITS: &str = "0123456789012345678901234567890123456789";

    let terminal = model(40, 10);
    terminal.write(format!("soft: {DIGITS}\r\nhard\r\nnewline\r\n").as_bytes());
    let frame = terminal.snapshot();
    // 40 columns hold the six-character prefix and 34 of the 40 digits.
    assert_eq!(row_text(&frame, 0), format!("soft: {}", &DIGITS[..34]));
    assert_eq!(row_text(&frame, 1), &DIGITS[34..]);
    assert!(
        soft_wrapped(&frame, 0),
        "the right margin sets DECAWM's flag"
    );
    assert!(!soft_wrapped(&frame, 1));
    // A hard newline never sets the flag, which is how reflow tells the two
    // kinds of line break apart.
    assert_eq!(row_text(&frame, 2), "hard");
    assert!(!soft_wrapped(&frame, 2));

    // Narrowing reflows the soft-wrapped line into two rows at the new width.
    terminal.resize(GridSize::new(24, 10), CELL);
    let narrow = terminal.snapshot();
    // 24 columns hold the prefix and 18 digits.
    assert_eq!(row_text(&narrow, 0), format!("soft: {}", &DIGITS[..18]));
    assert_eq!(row_text(&narrow, 1), &DIGITS[18..]);
    assert!(soft_wrapped(&narrow, 0));
    assert_eq!(row_text(&narrow, 2), "hard");
    assert_eq!(row_text(&narrow, 3), "newline");

    // Widening joins the two rows back into one logical line.
    terminal.resize(GridSize::new(50, 10), CELL);
    let wide = terminal.snapshot();
    assert_eq!(row_text(&wide, 0), format!("soft: {DIGITS}"));
    assert!(!soft_wrapped(&wide, 0));
    assert_eq!(row_text(&wide, 1), "hard");
    assert_eq!(row_text(&wide, 2), "newline");

    // A wide glyph that cannot fit in the last column wraps to the next row.
    // The row it leaves behind keeps a leading spacer flagged WRAPLINE, so the
    // glyph stays one cell pair rather than splitting across the margin.
    let cjk = model(5, 4);
    cjk.write("中文字|".as_bytes());
    let frame = cjk.snapshot();
    assert_eq!(cell(&frame, 0, 0).ch, '中');
    assert!(cell(&frame, 0, 1).attributes.wide_spacer);
    assert_eq!(cell(&frame, 0, 2).ch, '文');
    assert!(cell(&frame, 0, 3).attributes.wide_spacer);
    let margin = cell(&frame, 0, 4);
    assert!(margin.attributes.leading_wide_spacer);
    assert!(margin.attributes.wrapline);
    assert_eq!(row_text(&frame, 0), "中文");
    assert_eq!(cell(&frame, 1, 0).ch, '字');
    assert!(cell(&frame, 1, 0).attributes.wide);
    assert!(cell(&frame, 1, 1).attributes.wide_spacer);
    assert_eq!(row_text(&frame, 1), "字|");
    assert_eq!(cursor(&frame), (1, 3));

    // `GridSize` clamps a transient zero from the layout. Alacritty indexes the
    // last column and divides by the line count, and P0-09 recorded its reflow
    // never finishing when a grid with wide characters shrank to one column.
    assert_eq!(GridSize::MIN_COLUMNS, 2);
    let clamped = GridSize {
        columns: 1,
        screen_lines: 0,
    }
    .clamped();
    assert_eq!(clamped, GridSize::new(2, 1));
    assert_eq!(GridSize::new(0, 0), clamped);

    // Resizing a model that holds wide characters to one column and zero rows
    // therefore reaches Alacritty as 2x1 and returns; a regression would hang
    // the test instead of failing it, which is why P0-09 kept the clamp.
    let shrinking = model(10, 4);
    shrinking.write("中文中文".as_bytes());
    shrinking.resize(
        GridSize {
            columns: 1,
            screen_lines: 0,
        },
        CELL,
    );
    let frame = shrinking.snapshot();
    assert_eq!(shrinking.grid_size(), GridSize::new(2, 1));
    assert_eq!((frame.grid().columns, frame.grid().screen_lines), (2, 1));
    assert_eq!(frame.rows().len(), 1);
}

// ---------------------------------------------------------------------------
// OSC 8 hyperlinks
// ---------------------------------------------------------------------------

const WRAP_URI: &str = "https://example.test/wrap";

#[test]
fn osc8_hyperlinks_wrap_switch_resize_and_reset() {
    let terminal = model(10, 6);
    // ST-terminated link across a soft wrap: both rows keep the same link.
    terminal
        .write(format!("\x1b]8;id=wrap;{WRAP_URI}\x1b\\abcdefghijklm\x1b]8;;\x1b\\").as_bytes());
    let frame = terminal.snapshot();
    assert!(soft_wrapped(&frame, 0));
    for column in 0..10 {
        assert_eq!(
            link(&frame, 0, column),
            Some(("wrap".to_string(), WRAP_URI.to_string())),
            "row 0 column {column}"
        );
    }
    for column in 0..3 {
        assert_eq!(
            link(&frame, 1, column),
            Some(("wrap".to_string(), WRAP_URI.to_string())),
            "row 1 column {column}"
        );
    }
    assert_eq!(link(&frame, 1, 3), None);

    // BEL terminates the same OSC 8, and the close sequence ends the link so
    // the following text has no hyperlink.
    terminal.write(b"\x1b[3;1H\x1b]8;id=bel;https://example.test/bel\x07BEL\x1b]8;;\x07plain");
    let frame = terminal.snapshot();
    for column in 0..3 {
        assert_eq!(
            link(&frame, 2, column),
            Some(("bel".to_string(), "https://example.test/bel".to_string())),
            "BEL link at {column}"
        );
    }
    assert_eq!(link(&frame, 2, 3), None);

    // Switching straight from one link to the next splits the cells at the
    // boundary; the close sequence clears the attribute for new cells.
    terminal.write(
        b"\x1b[4;1H\x1b]8;id=one;https://example.test/one\x1b\\aa\
          \x1b]8;id=two;https://example.test/two\x1b\\bb\x1b]8;;\x1b\\cc",
    );
    let frame = terminal.snapshot();
    assert_eq!(link(&frame, 3, 0), link(&frame, 3, 1));
    assert_eq!(
        link(&frame, 3, 0),
        Some(("one".to_string(), "https://example.test/one".to_string()))
    );
    assert_eq!(
        link(&frame, 3, 2),
        Some(("two".to_string(), "https://example.test/two".to_string()))
    );
    assert_eq!(link(&frame, 3, 4), None);

    // A link without `id=` still gets an identifier from the parser, and two
    // adjacent id-less links never share one, so the view can tell them apart
    // even though the program sent no identifier. The generated value itself
    // is an implementation detail and is only required to be present.
    let id_less = model(10, 2);
    id_less.write(
        b"\x1b]8;;https://example.test/no-id/a\x07a\x1b]8;;https://example.test/no-id/b\x07b\
          \x1b]8;;\x07plain",
    );
    let frame = id_less.snapshot();
    let first = link(&frame, 0, 0).expect("the id-less link is stored");
    let second = link(&frame, 0, 1).expect("the second id-less link is stored");
    assert_eq!(first.1, "https://example.test/no-id/a");
    assert_eq!(second.1, "https://example.test/no-id/b");
    assert!(!first.0.is_empty(), "the parser generates an id");
    assert_ne!(first.0, second.0, "adjacent id-less links stay distinct");
    assert_eq!(link(&frame, 0, 2), None);

    // Links survive reflow. The blank lines above give the wider text room to
    // grow, so narrowing evicts an empty line instead of pushing half of the
    // linked text into the scrollback, and both reflowed rows stay visible.
    let resized = model(10, 8);
    resized.write(b"\r\n\r\n");
    resized.write(b"\x1b]8;id=size;https://example.test/size\x1b\\abcdef\x1b]8;;\x1b\\\r\n");
    assert_eq!(row_text(&resized.snapshot(), 2), "abcdef");
    resized.resize(GridSize::new(4, 8), CELL);
    let frame = resized.snapshot();
    assert_eq!(row_text(&frame, 1), "abcd");
    assert_eq!(row_text(&frame, 2), "ef");
    for (line, columns) in [(1, 4), (2, 2)] {
        for column in 0..columns {
            assert_eq!(
                link(&frame, line, column),
                Some(("size".to_string(), "https://example.test/size".to_string())),
                "narrowed cell {line}:{column}"
            );
        }
    }
    resized.resize(GridSize::new(20, 8), CELL);
    let frame = resized.snapshot();
    assert_eq!(row_text(&frame, 2), "abcdef");
    for column in 0..6 {
        assert_eq!(
            link(&frame, 2, column),
            Some(("size".to_string(), "https://example.test/size".to_string())),
            "widened cell {column}"
        );
    }
    assert_eq!(link(&frame, 2, 6), None);

    // RIS clears the current hyperlink attribute along with the screen, so
    // text written after it is not linked. vte 0.15.0 does not implement
    // DECSTR (`CSI ! p`), and the pinned Alacritty 0.26.0 therefore ignores it:
    // a link stays open across that sequence. Both halves are pinned, so
    // implementing DECSTR upstream fails the second half on purpose.
    let reset = model(10, 3);
    reset.write(b"\x1b]8;id=ris;https://example.test/ris\x1b\\aa\x1bcbb");
    let frame = reset.snapshot();
    assert_eq!(row_text(&frame, 0), "bb");
    assert_eq!(link(&frame, 0, 0), None, "RIS clears the open link");

    let soft_reset = model(10, 3);
    soft_reset.write(b"\x1b]8;id=decstr;https://example.test/decstr\x1b\\aa\x1b[!pbb");
    let frame = soft_reset.snapshot();
    assert_eq!(row_text(&frame, 0), "aabb");
    assert_eq!(
        link(&frame, 0, 2),
        Some((
            "decstr".to_string(),
            "https://example.test/decstr".to_string()
        ))
    );
}

// ---------------------------------------------------------------------------
// Prototype-over-Tauri advantages kept as regressions
// ---------------------------------------------------------------------------

#[test]
fn mouse_reporting_modes_activate_without_sgr_1006() {
    let terminal = model(10, 2);
    // P0-15: the Tauri client dropped X10-encoded reports because it only
    // subscribed to `onData`, so the native client must enable each protocol
    // without SGR 1006 and keep the encoding decision separate.
    for (mode, flag) in [
        (1000, Modes::MOUSE_REPORT_CLICK),
        (1002, Modes::MOUSE_DRAG),
        (1003, Modes::MOUSE_MOTION),
    ] {
        terminal.write(format!("\x1b[?{mode}h").as_bytes());
        let modes = terminal.modes();
        assert!(modes.contains(flag), "mode {mode} sets its flag");
        // `MOUSE_MODE` is the union of the three bits, so it is the mask a
        // view asks about with `intersects`, not a fourth flag.
        assert!(modes.intersects(Modes::MOUSE_MODE), "mode {mode}");
        assert_eq!(
            modes.bits() & Modes::MOUSE_MODE.bits(),
            flag.bits(),
            "Alacritty keeps the protocols mutually exclusive"
        );
        assert!(
            !modes.contains(Modes::SGR_MOUSE),
            "mode {mode} alone never implies SGR encoding"
        );
        assert!(terminal.is_mouse_reporting());

        terminal.write(format!("\x1b[?{mode}l").as_bytes());
        assert!(!terminal.modes().intersects(Modes::MOUSE_MODE));
        assert!(!terminal.is_mouse_reporting());
    }
}

#[test]
fn deccolm_132_column_toggle_clears_visible_screen() {
    let terminal = model(8, 3);
    // P0-15: vttest's 132-column test left stale cells in the Tauri client.
    // Alacritty runs VT100 DECCOLM's side effects without changing the column
    // count: it resets the scrolling region, clears the page and homes the
    // cursor, for both set and reset.
    for control in ["\x1b[?3h", "\x1b[?3l"] {
        terminal.write(b"AAA");
        assert_eq!(row_text(&terminal.snapshot(), 0), "AAA");
        terminal.write(control.as_bytes());
        let frame = terminal.snapshot();
        assert!(blank(&frame), "{control:?} clears the visible screen");
        assert_eq!(cursor(&frame), (0, 0), "{control:?} homes the cursor");
        assert_eq!(frame.grid().columns, 8, "no 132-column reflow happens");
    }
}
