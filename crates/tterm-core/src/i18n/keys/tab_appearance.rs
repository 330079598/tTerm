//! Catalogue keys for the Tab Appearance settings: how wide a tab is and
//! whether tabs show icons.
//!
//! These keys sit in their own module because the registry in [`super`] is at
//! its size limit; the catalogue test checks both lists.

use super::super::translate::TranslationKey;

translation_keys! {
    // The width of a tab, and the two width modes.
    TAB_WIDTH => "settings.tabWidth",
    TAB_WIDTH_DESC => "settings.tabWidthDesc",
    TAB_WIDTH_MODE => "settings.tabWidthMode",
    TAB_WIDTH_MODE_DESC => "settings.tabWidthModeDesc",
    TAB_WIDTH_ADAPTIVE => "settings.tabWidthAdaptive",
    TAB_WIDTH_STANDARD => "settings.tabWidthStandard",
    TAB_STANDARD_WIDTH => "settings.tabStandardWidth",
    TAB_STANDARD_WIDTH_RANGE => "settings.tabStandardWidthRange",
    // Tab icons.
    TAB_ICONS_TITLE => "tabIcons.title",
    TAB_ICONS_DESC => "tabIcons.description",
    TAB_ICONS_SHOW => "tabIcons.show",
    TAB_ICONS_SHOW_DESC => "tabIcons.showDescription",
}
