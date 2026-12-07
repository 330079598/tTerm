//! Reading theme files and turning them into the themes the dialog saves.

use std::path::Path;

use tterm_core::i18n::language::Language;
use tterm_core::theme::import::ThemeFileFormat;

use super::file::{MAX_THEME_FILE_BYTES, ThemeFilePicker, fallback_file_name, read_theme_file};
use super::source::{
    ParseOutcome, clamped_index, error_message, format_name, import_all_label, imported_from,
    imported_toast, name_is_valid, new_custom_themes, parse_source, stepped_index,
};
use crate::locale::Locale;

const GHOSTTY: &str = "\
palette = 0=#000000\n\
palette = 1=#cd3131\n\
palette = 2=#0dbc79\n\
palette = 3=#e5e510\n\
palette = 4=#2472c8\n\
palette = 5=#bc3fbc\n\
palette = 6=#11a8cd\n\
palette = 7=#e5e5e5\n\
palette = 8=#666666\n\
palette = 9=#f14c4c\n\
palette = 10=#23d18b\n\
palette = 11=#f5f543\n\
palette = 12=#3b8eea\n\
palette = 13=#d670d6\n\
palette = 14=#29b8db\n\
palette = 15=#ffffff\n\
background = #1e1e1e\n\
foreground = #cccccc";

const KITTY: &str = "\
## name: Dark Modern\n\
background #1e1e1e\n\
foreground #cccccc\n\
color0 #000000\n\
color1 #cd3131\n\
color2 #0dbc79\n\
color3 #e5e510\n\
color4 #2472c8\n\
color5 #bc3fbc\n\
color6 #11a8cd\n\
color7 #e5e5e5\n\
color8 #666666\n\
color9 #f14c4c\n\
color10 #23d18b\n\
color11 #f5f543\n\
color12 #3b8eea\n\
color13 #d670d6\n\
color14 #29b8db\n\
color15 #ffffff";

const ALACRITTY: &str = "\
[colors.primary]\n\
background = '#1e1e1e'\n\
foreground = '#cccccc'\n\
[colors.normal]\n\
black = \"#000000\"\n\
red = \"#cd3131\"\n\
green = \"#0dbc79\"\n\
yellow = \"#e5e510\"\n\
blue = \"#2472c8\"\n\
magenta = \"#bc3fbc\"\n\
cyan = \"#11a8cd\"\n\
white = \"#e5e5e5\"\n\
[colors.bright]\n\
black = \"#666666\"\n\
red = \"#f14c4c\"\n\
green = \"#23d18b\"\n\
yellow = \"#f5f543\"\n\
blue = \"#3b8eea\"\n\
magenta = \"#d670d6\"\n\
cyan = \"#29b8db\"\n\
white = \"#ffffff\"";

/// One Windows Terminal scheme, as the reference settings file writes it.
fn windows_scheme(name: &str) -> String {
    format!(
        "{{\"name\":\"{name}\",\"background\":\"#1E1E1E\",\"foreground\":\"#CCCCCC\",\
\"cursorColor\":\"#AEAFAD\",\"black\":\"#000000\",\"brightBlack\":\"#666666\",\
\"red\":\"#cd3131\",\"brightRed\":\"#f14c4c\",\"green\":\"#0dbc79\",\"brightGreen\":\"#23d18b\",\
\"yellow\":\"#e5e510\",\"brightYellow\":\"#f5f543\",\"blue\":\"#2472c8\",\"brightBlue\":\"#3b8eea\",\
\"purple\":\"#bc3fbc\",\"brightPurple\":\"#d670d6\",\"cyan\":\"#11a8cd\",\"brightCyan\":\"#29b8db\",\
\"white\":\"#e5e5e5\",\"brightWhite\":\"#ffffff\"}}"
    )
}

/// A compact iTerm2 plist with the 16 ANSI colours and the two surfaces.
fn iterm_colors() -> String {
    let mut text = String::from("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict>");
    for index in 0..16 {
        let value = f64::from(index) / 16.0;
        text.push_str(&format!(
            "<key>Ansi {index} Color</key><dict>\
<key>Red Component</key><real>{value}</real>\
<key>Green Component</key><real>{value}</real>\
<key>Blue Component</key><real>{value}</real></dict>"
        ));
    }
    text.push_str(
        "<key>Background Color</key><dict>\
<key>Red Component</key><real>0.1</real>\
<key>Green Component</key><real>0.1</real>\
<key>Blue Component</key><real>0.1</real></dict>",
    );
    text.push_str(
        "<key>Foreground Color</key><dict>\
<key>Red Component</key><real>0.9</real>\
<key>Green Component</key><real>0.9</real>\
<key>Blue Component</key><real>0.9</real></dict>",
    );
    text.push_str("</dict></plist>");
    text
}

fn locale() -> Locale {
    Locale::new(Language::En)
}

fn parsed(text: &str, file_name: &str) -> super::source::ParsedThemes {
    match parse_source(text, file_name) {
        Some(Ok(parsed)) => parsed,
        other => panic!("{file_name} should parse, got {other:?}"),
    }
}

fn failure(text: &str, file_name: &str) -> tterm_core::theme::import::ThemeImportError {
    match parse_source(text, file_name) {
        Some(Err(error)) => error,
        other => panic!("{file_name} should fail, got {other:?}"),
    }
}

#[test]
fn every_supported_format_parses_into_a_named_scheme() {
    let ghostty = parsed(GHOSTTY, "Dark Modern");
    assert_eq!(ghostty.format, ThemeFileFormat::Ghostty);
    assert_eq!(ghostty.themes.len(), 1);
    assert_eq!(ghostty.themes[0].name, "Dark Modern");
    assert_eq!(ghostty.themes[0].terminal.background, "#1e1e1e");
    assert_eq!(ghostty.themes[0].terminal.red, "#cd3131");

    let kitty = parsed(KITTY, "theme.conf");
    assert_eq!(kitty.format, ThemeFileFormat::Kitty);
    assert_eq!(kitty.themes.len(), 1);
    assert_eq!(kitty.themes[0].name, "Dark Modern");

    let alacritty = parsed(ALACRITTY, "dark_modern.toml");
    assert_eq!(alacritty.format, ThemeFileFormat::Alacritty);
    assert_eq!(alacritty.themes.len(), 1);
    assert_eq!(alacritty.themes[0].name, "dark_modern");
    assert_eq!(alacritty.themes[0].terminal.bright_white, "#ffffff");

    let plist = parsed(&iterm_colors(), "Dark Modern.itermcolors");
    assert_eq!(plist.format, ThemeFileFormat::Iterm);
    assert_eq!(plist.themes.len(), 1);
    assert_eq!(plist.themes[0].name, "Dark Modern");

    let windows = parsed(
        &format!(
            "{{\"schemes\":[{},{}]}}",
            windows_scheme("One"),
            windows_scheme("Two")
        ),
        "settings.json",
    );
    assert_eq!(windows.format, ThemeFileFormat::WindowsTerminal);
    assert_eq!(windows.themes.len(), 2);
    assert_eq!(windows.themes[0].name, "One");
    assert_eq!(windows.themes[1].name, "Two");

    let single = parsed(&windows_scheme("Single"), "single.json");
    assert_eq!(single.format, ThemeFileFormat::WindowsTerminal);
    assert_eq!(single.themes.len(), 1);
    assert_eq!(single.themes[0].name, "Single");
}

#[test]
fn an_unreadable_file_shows_the_reference_message() {
    let locale = locale();
    let unknown = failure("hello world", "notes.txt");
    assert_eq!(unknown.reason(), "unknownFormat");
    assert_eq!(
        error_message(&locale, &unknown),
        "This is not a theme tTerm can read. Use a Ghostty, Windows Terminal, iTerm2 \
(.itermcolors), Alacritty or kitty theme."
    );

    let invalid = failure("{\"schemes\": [", "broken.json");
    assert_eq!(invalid.reason(), "invalidFile");
    assert_eq!(
        error_message(&locale, &invalid),
        "This file is not valid JSON."
    );

    let missing = failure("palette = 0=#000000\nbackground = #111111", "");
    assert_eq!(missing.reason(), "missingColors");
    let message = error_message(&locale, &missing);
    assert!(
        message.starts_with("This theme is missing colors: "),
        "{message}"
    );
    assert!(message.contains("foreground"), "{message}");
    assert!(message.contains("color1"), "{message}");
}

#[test]
fn blank_text_is_no_attempt_at_all() {
    assert!(parse_source("   \n\t ", "empty.txt").is_none());
    assert!(parse_source("", "").is_none());
}

#[test]
fn a_single_scheme_takes_the_edited_name_and_the_format_description() {
    let theme = parsed(GHOSTTY, "Dark Modern");
    let description = imported_from(&locale(), theme.format);
    assert_eq!(description, "Imported from Ghostty");

    let planned = new_custom_themes(&theme.themes, Some("Mine"), &description, 7);
    assert_eq!(planned.len(), 1);
    assert_eq!(planned[0].name, "Mine");
    assert!(planned[0].is_custom);
    assert_eq!(planned[0].created_at, 7);
    assert_eq!(
        planned[0].description.as_str(),
        Some("Imported from Ghostty")
    );
    assert_eq!(
        planned[0].colors, theme.themes[0].colors,
        "the derived interface colours are saved"
    );
    assert_eq!(planned[0].terminal, theme.themes[0].terminal);

    assert!(name_is_valid("Mine"));
    assert!(!name_is_valid("   "));
    assert!(!name_is_valid(""));
}

#[test]
fn a_multi_scheme_file_keeps_every_name_in_one_batch() {
    let windows = parsed(
        &format!(
            "{{\"schemes\":[{},{}]}}",
            windows_scheme("One"),
            windows_scheme("Two")
        ),
        "settings.json",
    );
    let description = imported_from(&locale(), windows.format);
    assert_eq!(description, "Imported from Windows Terminal");
    let planned = new_custom_themes(&windows.themes, Some("Ignored"), &description, 9);

    assert_eq!(planned.len(), 2);
    assert_eq!(planned[0].name, "One");
    assert_eq!(planned[1].name, "Two");
    assert_eq!(import_all_label(&locale(), 2), "Import 2 themes");
    assert_eq!(imported_toast(&locale(), 2), "Imported 2 themes");
    assert_eq!(imported_toast(&locale(), 1), "Imported 1 theme");
}

#[test]
fn the_preview_index_clamps_and_the_arrow_keys_wrap() {
    assert_eq!(clamped_index(0, 3), Some(0));
    assert_eq!(clamped_index(5, 3), Some(2), "the last scheme is the floor");
    assert_eq!(clamped_index(0, 0), None);

    assert_eq!(stepped_index(0, 2, true), Some(1));
    assert_eq!(stepped_index(1, 2, true), Some(0), "down wraps to the top");
    assert_eq!(
        stepped_index(0, 2, false),
        Some(1),
        "up wraps to the bottom"
    );
    assert_eq!(stepped_index(0, 0, true), None);
}

#[test]
fn every_format_has_the_reference_display_name() {
    assert_eq!(format_name(ThemeFileFormat::Ghostty), "Ghostty");
    assert_eq!(
        format_name(ThemeFileFormat::WindowsTerminal),
        "Windows Terminal"
    );
    assert_eq!(format_name(ThemeFileFormat::Iterm), "iTerm2");
    assert_eq!(format_name(ThemeFileFormat::Alacritty), "Alacritty");
    assert_eq!(format_name(ThemeFileFormat::Kitty), "kitty");
}

#[test]
fn the_file_picker_seam_reads_utf8_and_explains_every_failure() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let theme = directory.path().join("Dark Modern");
    std::fs::write(&theme, GHOSTTY).expect("the fixture is written");
    assert_eq!(read_theme_file(&theme).as_deref(), Ok(GHOSTTY));
    assert_eq!(fallback_file_name(&theme).as_deref(), Some("Dark Modern"));

    let binary = directory.path().join("broken.bin");
    std::fs::write(&binary, [0xff_u8, 0xfe, 0x00]).expect("the fixture is written");
    let error = read_theme_file(&binary).expect_err("invalid UTF-8 is refused");
    assert!(error.contains("not UTF-8 text"), "{error}");

    let missing = directory.path().join("gone.json");
    let error = read_theme_file(&missing).expect_err("a missing file is refused");
    assert!(error.starts_with("Could not read "), "{error}");

    let huge = directory.path().join("huge.json");
    let bytes = vec![b' '; usize::try_from(MAX_THEME_FILE_BYTES).unwrap_or(0) + 1];
    std::fs::write(&huge, bytes).expect("the fixture is written");
    let error = read_theme_file(&huge).expect_err("an oversized file is refused");
    assert!(error.contains("larger than 4 MiB"), "{error}");

    let injected = ThemeFilePicker::with_reader(std::sync::Arc::new(|path: &Path| {
        Ok(format!("picked:{}", path.display()))
    }));
    assert_eq!(
        injected.read(Path::new("/themes/one")).as_deref(),
        Ok("picked:/themes/one")
    );
}

#[test]
fn an_empty_outcome_still_reports_its_error() {
    let outcome: Option<ParseOutcome> = parse_source("null", "null.json");
    assert!(matches!(outcome, Some(Err(_))));
}
