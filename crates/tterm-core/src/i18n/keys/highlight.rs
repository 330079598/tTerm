//! Catalogue keys for the Highlighting settings page: its labels, the rule
//! editor, the palette color names and the pattern errors.
//!
//! These keys sit in their own module because the registry in [`super`] is at
//! its size limit; the catalogue test checks both lists.

use super::super::translate::TranslationKey;

translation_keys! {
    // The page's sidebar entry and its own labels.
    SIDEBAR => "keywordHighlight.sidebar",
    TITLE => "keywordHighlight.title",
    DESCRIPTION => "keywordHighlight.description",
    ENABLED => "keywordHighlight.enabled",
    ENABLED_DESC => "keywordHighlight.enabledDesc",
    DEFAULT_SET => "keywordHighlight.defaultSet",
    DEFAULT_SET_DESC => "keywordHighlight.defaultSetDesc",
    ALTERNATE_SCREEN => "keywordHighlight.alternateScreen",
    ALTERNATE_SCREEN_DESC => "keywordHighlight.alternateScreenDesc",
    // The list of sets.
    SETS => "keywordHighlight.sets",
    SETS_DESC => "keywordHighlight.setsDesc",
    EDITING_SET => "keywordHighlight.editingSet",
    BUILTIN_SET_NAME => "keywordHighlight.builtinSetName",
    UNNAMED_SET => "keywordHighlight.unnamedSet",
    SET_NAME => "keywordHighlight.setName",
    NEW_SET => "keywordHighlight.newSet",
    NEW_SET_NAME => "keywordHighlight.newSetName",
    DUPLICATE_SET => "keywordHighlight.duplicateSet",
    COPY_NAME => "keywordHighlight.copyName",
    RENAME_SET => "keywordHighlight.renameSet",
    DELETE_SET => "keywordHighlight.deleteSet",
    DELETE_SET_TITLE => "keywordHighlight.deleteSetTitle",
    DELETE_SET_DESC => "keywordHighlight.deleteSetDesc",
    RESTORE_BUILTIN => "keywordHighlight.restoreBuiltin",
    RESTORE_BUILTIN_TITLE => "keywordHighlight.restoreBuiltinTitle",
    RESTORE_BUILTIN_DESC => "keywordHighlight.restoreBuiltinDesc",
    // The rules of the set being edited.
    RULES => "keywordHighlight.rules",
    NO_RULES => "keywordHighlight.noRules",
    ADD_RULE => "keywordHighlight.addRule",
    RULE_ENABLED => "keywordHighlight.ruleEnabled",
    RULE_INACTIVE => "keywordHighlight.ruleInactive",
    EMPTY_PATTERN => "keywordHighlight.emptyPattern",
    MOVE_UP => "keywordHighlight.moveUp",
    MOVE_DOWN => "keywordHighlight.moveDown",
    DELETE_RULE => "keywordHighlight.deleteRule",
    // The rule editor.
    PATTERN => "keywordHighlight.pattern",
    KEYWORD_PLACEHOLDER => "keywordHighlight.keywordPlaceholder",
    REGEX_PLACEHOLDER => "keywordHighlight.regexPlaceholder",
    KIND => "keywordHighlight.kind",
    KIND_KEYWORD => "keywordHighlight.kindKeyword",
    KIND_REGEX => "keywordHighlight.kindRegex",
    CASE_SENSITIVE => "keywordHighlight.caseSensitive",
    WHOLE_WORD => "keywordHighlight.wholeWord",
    FOREGROUND => "keywordHighlight.foreground",
    BACKGROUND => "keywordHighlight.background",
    COLOR_NONE => "keywordHighlight.colorNone",
    COLOR_CUSTOM => "keywordHighlight.colorCustom",
    // The palette color names, in `HIGHLIGHT_PALETTE_COLORS` order.
    COLOR_RED => "keywordHighlight.colors.red",
    COLOR_GREEN => "keywordHighlight.colors.green",
    COLOR_YELLOW => "keywordHighlight.colors.yellow",
    COLOR_BLUE => "keywordHighlight.colors.blue",
    COLOR_MAGENTA => "keywordHighlight.colors.magenta",
    COLOR_CYAN => "keywordHighlight.colors.cyan",
    COLOR_WHITE => "keywordHighlight.colors.white",
    COLOR_BLACK => "keywordHighlight.colors.black",
    COLOR_BRIGHT_RED => "keywordHighlight.colors.brightRed",
    COLOR_BRIGHT_GREEN => "keywordHighlight.colors.brightGreen",
    COLOR_BRIGHT_YELLOW => "keywordHighlight.colors.brightYellow",
    COLOR_BRIGHT_BLUE => "keywordHighlight.colors.brightBlue",
    COLOR_BRIGHT_MAGENTA => "keywordHighlight.colors.brightMagenta",
    COLOR_BRIGHT_CYAN => "keywordHighlight.colors.brightCyan",
    COLOR_BRIGHT_WHITE => "keywordHighlight.colors.brightWhite",
    COLOR_BRIGHT_BLACK => "keywordHighlight.colors.brightBlack",
    // Why a pattern cannot be used.
    ERROR_INVALID => "keywordHighlight.errors.invalid",
    ERROR_MATCHES_EMPTY => "keywordHighlight.errors.matchesEmpty",
    // The sample output the page colors.
    PREVIEW => "keywordHighlight.preview",
    PREVIEW_DESC => "keywordHighlight.previewDesc",
    PREVIEW_EDIT => "keywordHighlight.previewEdit",
    PREVIEW_SAMPLE => "keywordHighlight.previewSample",
}

/// The label of a terminal palette color, if the catalogue names it.
pub fn palette_color_key(name: &str) -> Option<TranslationKey> {
    match name {
        "red" => Some(COLOR_RED),
        "green" => Some(COLOR_GREEN),
        "yellow" => Some(COLOR_YELLOW),
        "blue" => Some(COLOR_BLUE),
        "magenta" => Some(COLOR_MAGENTA),
        "cyan" => Some(COLOR_CYAN),
        "white" => Some(COLOR_WHITE),
        "black" => Some(COLOR_BLACK),
        "brightRed" => Some(COLOR_BRIGHT_RED),
        "brightGreen" => Some(COLOR_BRIGHT_GREEN),
        "brightYellow" => Some(COLOR_BRIGHT_YELLOW),
        "brightBlue" => Some(COLOR_BRIGHT_BLUE),
        "brightMagenta" => Some(COLOR_BRIGHT_MAGENTA),
        "brightCyan" => Some(COLOR_BRIGHT_CYAN),
        "brightWhite" => Some(COLOR_BRIGHT_WHITE),
        "brightBlack" => Some(COLOR_BRIGHT_BLACK),
        _ => None,
    }
}

/// The message for a pattern problem `highlightPatternError` reports: `"empty"`
/// for a missing pattern, or the error for one that cannot compile or would
/// color nothing.
pub fn error_key(code: &str) -> Option<TranslationKey> {
    match code {
        "empty" => Some(EMPTY_PATTERN),
        "invalid" => Some(ERROR_INVALID),
        "matchesEmpty" => Some(ERROR_MATCHES_EMPTY),
        _ => None,
    }
}
