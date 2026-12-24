//! The per-editor highlight language choice and its searchable menu.
//!
//! Auto picks a grammar from the remote path and loaded text (including a
//! first-line shebang); a manual choice overrides it until Auto rechecks.

use gpui_kit::component::searchable_list::{SearchableListItem, SearchableVec};
use gpui_kit::component::select::{SelectEvent, SelectState};
use gpui_kit::prelude::*;
use gpui_kit::{App, SharedString, Window, div};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::workspace::editor_language::{LANGUAGES, detect};

use crate::locale::Locale;

/// The syntax id that leaves the text unhighlighted.
const PLAIN_TEXT_ID: &str = "text";

/// What the user chose for one editor: automatic detection or a fixed
/// grammar. A fixed `"text"` is the explicit Plain Text choice.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum LanguageMode {
    /// Detect from the remote path and loaded text.
    #[default]
    Auto,
    /// Keep the grammar with this syntax id.
    Fixed(&'static str),
}

impl LanguageMode {
    /// The stable part of a menu row's debug selector.
    fn id(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Fixed(id) => id,
        }
    }
}

/// One editor's language choice and the grammar Auto last detected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct EditorLanguage {
    mode: LanguageMode,
    detected: &'static str,
}

impl EditorLanguage {
    /// Starts in Auto with the remote path's detection; a load adds the text.
    pub(super) fn new(path: &str) -> Self {
        Self {
            mode: LanguageMode::Auto,
            detected: detect(path, ""),
        }
    }

    /// The current choice.
    pub(super) fn mode(&self) -> &LanguageMode {
        &self.mode
    }

    /// The syntax id Auto last detected.
    pub(super) fn detected(&self) -> &'static str {
        self.detected
    }

    /// The syntax id the editor should be showing.
    pub(super) fn resolved(&self) -> &'static str {
        match &self.mode {
            LanguageMode::Auto => self.detected,
            LanguageMode::Fixed(id) => id,
        }
    }

    /// Rechecks a newly loaded file. A manual choice still wins.
    pub(super) fn refresh_detection(&mut self, path: &str, content: &str) {
        self.detected = detect(path, content);
    }

    /// Applies a choice. Choosing Auto rechecks the current path and text, and
    /// the resolved syntax id is returned for the editor to compare against
    /// the grammar it already has.
    pub(super) fn choose(&mut self, mode: LanguageMode, path: &str, content: &str) -> &'static str {
        self.mode = mode;
        if matches!(self.mode, LanguageMode::Auto) {
            self.detected = detect(path, content);
        }
        self.resolved()
    }
}

/// One row in the language menu.
#[derive(Clone)]
pub(super) struct LanguageOption {
    mode: LanguageMode,
    label: SharedString,
}

impl LanguageOption {
    fn new(mode: LanguageMode, label: impl Into<SharedString>) -> Self {
        Self {
            mode,
            label: label.into(),
        }
    }
}

impl SearchableListItem for LanguageOption {
    type Value = LanguageMode;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &LanguageMode {
        &self.mode
    }

    fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        query.is_empty()
            || self.label.to_lowercase().contains(&query)
            || self.mode.id().eq_ignore_ascii_case(&query)
    }

    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let selector = format!("remote-editor-language-option-{}", self.mode.id());
        div()
            .debug_selector(move || selector.clone())
            .child(self.label.clone())
    }
}

/// The type of the language menu state one editor owns.
pub(super) type LanguageSelectState = SelectState<SearchableVec<LanguageOption>>;

/// The event a chosen row emits, named for the view subscriptions.
pub(super) type LanguageSelectEvent = SelectEvent<SearchableVec<LanguageOption>>;

/// All menu choices, with Auto first, Plain Text second, then core languages.
pub(super) fn language_options(locale: &Locale, detected: &str) -> SearchableVec<LanguageOption> {
    let mut options = Vec::with_capacity(LANGUAGES.len() + 2);
    options.push(LanguageOption::new(
        LanguageMode::Auto,
        auto_label(locale, detected),
    ));
    options.push(LanguageOption::new(
        LanguageMode::Fixed(PLAIN_TEXT_ID),
        translate(locale, keys::sftp::REMOTE_EDITOR_LANGUAGE_PLAIN_TEXT),
    ));
    for &(id, name) in LANGUAGES {
        options.push(LanguageOption::new(
            LanguageMode::Fixed(id),
            name.to_owned(),
        ));
    }
    SearchableVec::new(options)
}

/// The menu's accessible name.
pub(super) fn language_label(locale: &Locale) -> String {
    translate(locale, keys::sftp::REMOTE_EDITOR_LANGUAGE)
}

/// The search placeholder inside the open menu.
pub(super) fn language_search_placeholder(locale: &Locale) -> String {
    translate(locale, keys::sftp::REMOTE_EDITOR_LANGUAGE_SEARCH)
}

/// The Auto row's localized label with the detected grammar beside it.
fn auto_label(locale: &Locale, detected: &str) -> String {
    let name = language_display_name(locale, detected);
    let arguments = [("language", ArgumentValue::Text(&name))];
    locale
        .translate(
            TranslationRequest::new(keys::sftp::REMOTE_EDITOR_LANGUAGE_AUTO_WITH)
                .arguments(&arguments),
        )
        .unwrap_or_else(|_| {
            keys::sftp::REMOTE_EDITOR_LANGUAGE_AUTO_WITH
                .as_str()
                .to_owned()
        })
}

/// A grammar's display name, with Plain Text localized.
fn language_display_name(locale: &Locale, id: &str) -> String {
    if id == PLAIN_TEXT_ID {
        return translate(locale, keys::sftp::REMOTE_EDITOR_LANGUAGE_PLAIN_TEXT);
    }
    LANGUAGES
        .iter()
        .find_map(|(language, name)| (*language == id).then_some(*name))
        .map_or_else(|| id.to_owned(), str::to_owned)
}

fn translate(locale: &Locale, key: TranslationKey) -> String {
    locale.text(key).unwrap_or_else(|_| key.as_str().to_owned())
}
