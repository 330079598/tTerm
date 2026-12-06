//! Catalogue keys for the About dialog and the maintenance settings row.
//!
//! These keys sit in their own module because the registry in [`super`] is at
//! its size limit; the catalogue test checks both lists.

use super::super::translate::TranslationKey;

translation_keys! {
    APP_VERSION => "app.version",
    COMMON_OPEN => "common.open",
    SETTINGS_MAINTENANCE => "settings.maintenance",
    SETTINGS_CLEAR_SESSION => "settings.clearSession",
    SETTINGS_CLEAR_SESSION_DESC => "settings.clearSessionDesc",
    SETTINGS_CLEAR_SESSION_CONFIRM => "settings.clearSessionConfirm",
    SETTINGS_ABOUT => "settings.about",
    ACKNOWLEDGEMENTS => "about.acknowledgements",
    ACKNOWLEDGEMENTS_DESC => "about.acknowledgementsDesc",
    PROJECT_TAURI => "about.projects.tauri",
    PROJECT_XTERM => "about.projects.xterm",
    PROJECT_RUSSH => "about.projects.russh",
    PROJECT_REACT => "about.projects.react",
    PROJECT_CODEMIRROR => "about.projects.codemirror",
    PROJECT_PORTABLE_PTY => "about.projects.portablePty",
    PROJECT_TOKIO => "about.projects.tokio",
    PROJECT_RUSTLS => "about.projects.rustls",
    PROJECT_SQLITE => "about.projects.sqlite",
    PROJECT_TAILWIND => "about.projects.tailwind",
    PROJECT_LUCIDE => "about.projects.lucide",
    PROJECT_MATERIAL_ICONS => "about.projects.materialIcons",
    PROJECT_COLOR_SCHEMES => "about.projects.colorSchemes",
}
