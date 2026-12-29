//! Catalogue keys referenced by the GPUI client.
//!
//! The macro below adds every declared key to [`ALL`], so the catalogue tests
//! cannot miss a production reference added to this registry. Each submodule
//! also declares its own `ALL`, which the catalogue test checks with this one.
//!
//! Each submodule holds the keys of the page or panel it is named after.
macro_rules! translation_keys {
    ($($name:ident => $key:literal),+ $(,)?) => {
        $(
            #[doc = concat!("The catalogue key `", $key, "`.")]
            pub const $name: TranslationKey = TranslationKey::new($key);
        )+
        /// Every key the GPUI client references.
        pub const ALL: &[TranslationKey] = &[$($name),+];
    };
}

pub mod about;
pub mod broadcast;
pub mod collapsed_tabs;
pub mod command_library;
pub mod composer;
pub mod connection;
pub mod cursor_animation;
pub mod general;
pub mod highlight;
pub mod keymap;
pub mod log_library;
pub mod logging_settings;
pub mod mcp;
pub mod notifications;
pub mod profile_groups;
pub mod proxies;
pub mod security;
pub mod serial;
pub mod server_monitor;
pub mod sftp;
pub mod startup;
pub mod system_integration;
pub mod tab_appearance;
pub mod terminal_context;
pub mod terminal_log;
pub mod theme_editor;
pub mod transfer;
pub mod tunnels;
pub mod updates;
pub mod window;
pub mod window_appearance;
pub mod zmodem;

pub mod catalog;
pub use catalog::*;
