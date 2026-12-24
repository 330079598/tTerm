//! Registers the highlight grammars the remote editor can open with.
//!
//! Detection lives in `core::workspace::editor_language`; this module maps its
//! canonical language ids to the pinned gpui-kit LanguageRegistry. Registration
//! is synchronous, idempotent and touches no files or parser factories.

mod queries;

#[cfg(test)]
mod tests;

use std::sync::Once;

use gpui_kit::component::highlighter::{GrammarConfig, LanguageRegistry};

/// Registers the extra and amended grammar configurations exactly once.
///
/// The built-in grammars stay in the registry under their canonical names.
/// This only adds the server configuration formats the language pack lacks and
/// replaces the highlight query of the five built-in grammars that ship with an
/// empty one.
pub(crate) fn ensure_registered() {
    static REGISTERED: Once = Once::new();

    REGISTERED.call_once(|| {
        register_config_grammars();
        register_highlight_queries();
    });
}

/// Registers grammars that are not part of gpui-kit's language pack.
fn register_config_grammars() {
    let registry = LanguageRegistry::singleton();

    registry.register(
        "nginx",
        &GrammarConfig::new(
            "nginx",
            tree_sitter_nginx::LANGUAGE.into(),
            Vec::new(),
            queries::NGINX,
            "",
            "",
        ),
    );
    registry.register(
        "dockerfile",
        &GrammarConfig::new(
            "dockerfile",
            tree_sitter_containerfile::LANGUAGE.into(),
            Vec::new(),
            queries::DOCKERFILE,
            "",
            "",
        ),
    );
    registry.register(
        "dotenv",
        &GrammarConfig::new(
            "dotenv",
            tree_sitter_properties::LANGUAGE.into(),
            Vec::new(),
            queries::DOTENV,
            "",
            "",
        ),
    );
    registry.register(
        "ini",
        &GrammarConfig::new(
            "ini",
            tree_sitter_ini::LANGUAGE.into(),
            Vec::new(),
            queries::INI,
            "",
            "",
        ),
    );
    registry.register(
        "systemd",
        &GrammarConfig::new(
            "systemd",
            tree_sitter_ini::LANGUAGE.into(),
            Vec::new(),
            queries::SYSTEMD,
            "",
            "",
        ),
    );
    registry.register(
        "properties",
        &GrammarConfig::new(
            "properties",
            tree_sitter_properties::LANGUAGE.into(),
            Vec::new(),
            queries::PROPERTIES,
            "",
            "",
        ),
    );
    registry.register(
        "ssh_config",
        &GrammarConfig::new(
            "ssh_config",
            tree_sitter_properties::LANGUAGE.into(),
            Vec::new(),
            queries::SSH_CONFIG,
            "",
            "",
        ),
    );
    registry.register(
        "apache",
        &GrammarConfig::new(
            "apache",
            tree_sitter_properties::LANGUAGE.into(),
            Vec::new(),
            queries::APACHE,
            "",
            "",
        ),
    );
}

/// Replaces the highlight queries that gpui-kit leaves empty.
fn register_highlight_queries() {
    let registry = LanguageRegistry::singleton();
    for (language, highlights) in [
        ("cmake", queries::CMAKE),
        ("csharp", queries::CSHARP),
        ("graphql", queries::GRAPHQL),
        ("proto", queries::PROTO),
        ("swift", queries::SWIFT),
    ] {
        if let Some(mut config) = registry.language(language) {
            config.highlights = highlights.into();
            registry.register(language, &config);
        }
    }
}
