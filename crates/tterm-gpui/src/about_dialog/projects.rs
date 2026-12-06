//! The open source projects the Acknowledgements section links to.
//!
//! The list is the reference page's list, in its order: a test renders every
//! entry, so a project that loses its row or its link fails there.

use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;

/// The project's own home page or repository, opened from the footer.
pub(super) const REPOSITORY_URL: &str = "https://github.com/330079598/tTerm";

/// One open source project the dialog thanks.
pub(super) struct Project {
    /// The name shown on the card, which stays in English in every language.
    pub(super) name: &'static str,
    /// The catalogue key that describes what the project does.
    pub(super) description: TranslationKey,
    /// The page a click on the card opens.
    pub(super) url: &'static str,
}

/// Every acknowledgement, in the order the reference page shows them.
pub(super) const PROJECTS: [Project; 13] = [
    Project {
        name: "Tauri",
        description: keys::about::PROJECT_TAURI,
        url: "https://tauri.app",
    },
    Project {
        name: "xterm.js",
        description: keys::about::PROJECT_XTERM,
        url: "https://xtermjs.org",
    },
    Project {
        name: "russh",
        description: keys::about::PROJECT_RUSSH,
        url: "https://github.com/Eugeny/russh",
    },
    Project {
        name: "React",
        description: keys::about::PROJECT_REACT,
        url: "https://react.dev",
    },
    Project {
        name: "CodeMirror",
        description: keys::about::PROJECT_CODEMIRROR,
        url: "https://codemirror.net",
    },
    Project {
        name: "portable-pty",
        description: keys::about::PROJECT_PORTABLE_PTY,
        url: "https://github.com/wezterm/wezterm/tree/main/pty",
    },
    Project {
        name: "Tokio",
        description: keys::about::PROJECT_TOKIO,
        url: "https://tokio.rs",
    },
    Project {
        name: "rustls · ring",
        description: keys::about::PROJECT_RUSTLS,
        url: "https://github.com/rustls/rustls",
    },
    Project {
        name: "SQLite",
        description: keys::about::PROJECT_SQLITE,
        url: "https://sqlite.org",
    },
    Project {
        name: "Tailwind CSS",
        description: keys::about::PROJECT_TAILWIND,
        url: "https://tailwindcss.com",
    },
    Project {
        name: "Lucide",
        description: keys::about::PROJECT_LUCIDE,
        url: "https://lucide.dev",
    },
    Project {
        name: "Material Icon Theme",
        description: keys::about::PROJECT_MATERIAL_ICONS,
        url: "https://github.com/material-extensions/vscode-material-icon-theme",
    },
    Project {
        name: "iTerm2-Color-Schemes",
        description: keys::about::PROJECT_COLOR_SCHEMES,
        url: "https://github.com/mbadolato/iTerm2-Color-Schemes",
    },
];
