//! The open source projects the Acknowledgements section links to.
//!
//! The list names the projects the GPUI client is built on: GPUI and gpui-kit
//! for the interface, alacritty_terminal for the terminal, and the shared service
//! crates behind SSH, local shells, storage and theming. The tests pin the
//! names, links and count, so a project that disappears or changes its address
//! fails there.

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

/// Every acknowledgement, in the order the dialog shows them.
pub(super) const PROJECTS: [Project; 10] = [
    Project {
        name: "GPUI",
        description: keys::about::PROJECT_GPUI,
        url: "https://github.com/zed-industries/zed/tree/main/crates/gpui",
    },
    Project {
        name: "gpui-kit",
        description: keys::about::PROJECT_GPUI_KIT,
        url: "https://github.com/longbridge/gpui-kit",
    },
    Project {
        name: "Alacritty",
        description: keys::about::PROJECT_ALACRITTY,
        url: "https://github.com/alacritty/alacritty",
    },
    Project {
        name: "russh",
        description: keys::about::PROJECT_RUSSH,
        url: "https://github.com/Eugeny/russh",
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
        name: "Lucide",
        description: keys::about::PROJECT_LUCIDE,
        url: "https://lucide.dev",
    },
    Project {
        name: "iTerm2-Color-Schemes",
        description: keys::about::PROJECT_COLOR_SCHEMES,
        url: "https://github.com/mbadolato/iTerm2-Color-Schemes",
    },
];
