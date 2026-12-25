//! Reading a pasted or picked theme file and turning its schemes into themes.
//!
//! One file can hold several schemes (a Windows Terminal `settings.json` that
//! lists them), so the dialog keeps every scheme with its derived interface
//! colours and its `terminal` palette. Deriving the colours once per parse keeps
//! the live preview and the scheme rows a paint, not a recomputation on every
//! frame.

use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::theme::derivation::TerminalScheme;
use tterm_core::theme::derivation::{derive_theme_colors, terminal_palette_from_scheme};
use tterm_core::theme::import::{
    ImportedScheme, ThemeFileFormat, ThemeImport, ThemeImportError, parse_theme_file,
};
use tterm_core::theme::types::NewCustomTheme;
use tterm_terminal::theme::{OptionalText, PaletteText, ThemeColors};

use crate::locale::Locale;

/// One scheme of a parsed file, with the colours the dialog shows and saves.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ImportedTheme {
    /// The scheme name, or the file name when the scheme has none.
    pub(crate) name: String,
    /// The interface colours derived from the palette.
    pub(crate) colors: ThemeColors,
    /// The `terminal` palette the scheme fills out to.
    pub(crate) terminal: PaletteText,
}

/// The schemes a theme file holds, ready to preview and import.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ParsedThemes {
    /// The detected file format.
    pub(crate) format: ThemeFileFormat,
    /// The schemes, in file order.
    pub(crate) themes: Vec<ImportedTheme>,
}

/// A parse attempt: the schemes, or why the text is not a theme.
pub(crate) type ParseOutcome = Result<ParsedThemes, ThemeImportError>;

/// Parses `text`, naming an unnamed scheme after `file_name`.
///
/// Blank text is not a parse failure: it is no attempt at all, so the dialog
/// shows neither an error nor a preview.
pub(crate) fn parse_source(text: &str, file_name: &str) -> Option<ParseOutcome> {
    if text.trim().is_empty() {
        return None;
    }
    Some(parse_theme_file(text, file_name).map(|import| ParsedThemes::from_import(&import)))
}

impl ParsedThemes {
    fn from_import(import: &ThemeImport) -> Self {
        Self {
            format: import.format,
            themes: import
                .schemes
                .iter()
                .map(ImportedTheme::from_scheme)
                .collect(),
        }
    }
}

impl ImportedTheme {
    fn from_scheme(scheme: &ImportedScheme) -> Self {
        let terminal = terminal_palette_from_scheme(&palette_scheme(scheme));
        let colors = derive_theme_colors(&terminal);
        Self {
            name: scheme.name.clone(),
            colors,
            terminal,
        }
    }
}

/// Maps the importer's complete scheme onto the derivation input.
///
/// Every value is present, so the optional fields are filled in as values; the
/// palette entries keep their order, which is how the ANSI colours line up.
fn palette_scheme(scheme: &ImportedScheme) -> TerminalScheme {
    TerminalScheme {
        background: OptionalText::from(scheme.background.clone()),
        foreground: OptionalText::from(scheme.foreground.clone()),
        palette: scheme.palette.iter().cloned().map(Some).collect(),
        cursor: optional(&scheme.cursor),
        cursor_text: optional(&scheme.cursor_text),
        selection_background: optional(&scheme.selection_background),
        selection_foreground: optional(&scheme.selection_foreground),
        ..TerminalScheme::default()
    }
}

fn optional(value: &Option<String>) -> OptionalText {
    value
        .as_deref()
        .map_or(OptionalText::Missing, OptionalText::from)
}

/// Whether the single-scheme Name field holds a usable name.
pub(crate) fn name_is_valid(name: &str) -> bool {
    !name.trim().is_empty()
}

/// The scheme a preview shows, clamped to the last one as the reference does.
pub(crate) fn clamped_index(selected: usize, count: usize) -> Option<usize> {
    count.checked_sub(1).map(|last| selected.min(last))
}

/// The next scheme index, wrapping around at both ends.
pub(crate) fn stepped_index(current: usize, count: usize, forward: bool) -> Option<usize> {
    if count == 0 {
        return None;
    }
    Some(if forward {
        (current + 1) % count
    } else {
        (current + count - 1) % count
    })
}

/// The name the reference dialog shows for one format.
pub(crate) fn format_name(format: ThemeFileFormat) -> &'static str {
    match format {
        ThemeFileFormat::Ghostty => "Ghostty",
        ThemeFileFormat::WindowsTerminal => "Windows Terminal",
        ThemeFileFormat::Iterm => "iTerm2",
        ThemeFileFormat::Alacritty => "Alacritty",
        ThemeFileFormat::Kitty => "kitty",
    }
}

/// The banner a failed parse shows: the missing colours, or why the file is
/// not a theme.
pub(crate) fn error_message(locale: &Locale, error: &ThemeImportError) -> String {
    match error {
        ThemeImportError::MissingColors(missing) => {
            let colors = missing.join(", ");
            text(
                locale,
                TranslationRequest::new(keys::theme_editor::THEME_IMPORT_MISSING_COLORS)
                    .arguments(&[("colors", ArgumentValue::Text(&colors))]),
            )
        }
        ThemeImportError::InvalidFile => text(
            locale,
            TranslationRequest::new(keys::theme_editor::THEME_IMPORT_INVALID_FILE),
        ),
        ThemeImportError::UnknownFormat => text(
            locale,
            TranslationRequest::new(keys::theme_editor::THEME_IMPORT_UNKNOWN_FORMAT),
        ),
    }
}

/// `Ghostty theme`: the banner a successful parse shows.
pub(crate) fn detected_line(locale: &Locale, format: ThemeFileFormat) -> String {
    text(
        locale,
        TranslationRequest::new(keys::theme_editor::THEME_IMPORT_DETECTED)
            .arguments(&[("format", ArgumentValue::Text(format_name(format)))]),
    )
}

/// `3 themes, all will be imported`, shown beside the format of a multi-scheme
/// file.
pub(crate) fn scheme_count_line(locale: &Locale, count: usize) -> String {
    text(
        locale,
        TranslationRequest::new(keys::theme_editor::THEME_IMPORT_SCHEME_COUNT).count(count as f64),
    )
}

/// `Imported from Ghostty`: the description every imported theme carries.
pub(crate) fn imported_from(locale: &Locale, format: ThemeFileFormat) -> String {
    text(
        locale,
        TranslationRequest::new(keys::theme_editor::THEME_IMPORT_IMPORTED_FROM)
            .arguments(&[("format", ArgumentValue::Text(format_name(format)))]),
    )
}

/// `Import 3 themes`: the confirm button of a multi-scheme file.
pub(crate) fn import_all_label(locale: &Locale, count: usize) -> String {
    text(
        locale,
        TranslationRequest::new(keys::theme_editor::THEME_IMPORT_IMPORT_ALL).count(count as f64),
    )
}

/// `Imported 2 themes`: the toast a finished import shows.
pub(crate) fn imported_toast(locale: &Locale, count: usize) -> String {
    text(
        locale,
        TranslationRequest::new(keys::theme_editor::THEME_IMPORT_IMPORTED).count(count as f64),
    )
}

/// The themes to save for one import.
///
/// `single_name` names the only scheme of a single-scheme file and is what the
/// user edited in the Name field; a multi-scheme file keeps every scheme name.
pub(crate) fn new_custom_themes(
    themes: &[ImportedTheme],
    single_name: Option<&str>,
    description: &str,
    now: i64,
) -> Vec<NewCustomTheme> {
    let single = themes.len() == 1;
    themes
        .iter()
        .map(|theme| NewCustomTheme {
            name: if single {
                single_name.unwrap_or(&theme.name).to_string()
            } else {
                theme.name.clone()
            },
            description: OptionalText::from(description),
            colors: theme.colors.clone(),
            terminal: theme.terminal.clone(),
            base_theme: OptionalText::Missing,
            is_custom: true,
            created_at: now,
            updated_at: now,
        })
        .collect()
}

fn text(locale: &Locale, request: TranslationRequest<'_>) -> String {
    let key: TranslationKey = request.key;
    locale.translate(request).unwrap_or_else(|error| {
        eprintln!("tterm-gpui: failed to translate a theme import label: {error}");
        key.as_str().to_string()
    })
}
