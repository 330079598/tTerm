//! The config and appearance subscriptions that keep a window's theme live.

use crate::app::window::Prototype;
use crate::config_state::general::LanguageChanged;
use crate::config_state::window_appearance::WindowAppearanceChanged;
use crate::config_state::{ConfigState, ThemeChanged};
use crate::locale::Locale;
use crate::settings::theme::{ThemePreviewRequested, ThemeSetting};
use gpui_kit::{Context, Entity, Subscription};

/// Subscribes the window to transient previews from the appearance editor.
pub(super) fn subscribe_theme_preview(
    cx: &mut Context<Prototype>,
    theme_setting: &Entity<ThemeSetting>,
) -> Subscription {
    cx.subscribe(
        theme_setting,
        |prototype, _, event: &ThemePreviewRequested, cx| {
            prototype.apply_resolved_theme(event.resolved.clone(), cx);
        },
    )
}

/// Subscribes the window to theme changes the config accepted and saved.
pub(super) fn subscribe_theme_changes(
    cx: &mut Context<Prototype>,
    config: &Entity<ConfigState>,
) -> Subscription {
    cx.subscribe(config, |prototype, _, _: &ThemeChanged, cx| {
        prototype.refresh_theme(cx)
    })
}

/// Subscribes the window to language changes the config accepted and saved, so
/// every label reads from the shared catalogue in the new language at once.
pub(super) fn subscribe_language_changes(
    cx: &mut Context<Prototype>,
    config: &Entity<ConfigState>,
) -> Subscription {
    cx.subscribe(config, |prototype, _, event: &LanguageChanged, cx| {
        prototype
            .ui
            .locale
            .update(cx, |locale, cx| locale.set_language(event.language, cx));
        // The About dialog keeps its own copy of the language, so it repaints
        // in the new one without being reopened.
        let language = event.language;
        prototype.ui.about_dialog.update(cx, |dialog, cx| {
            dialog.set_locale(Locale::new(language), cx);
        });
        prototype.ui.startup_unlock.dialog.update(cx, |dialog, cx| {
            dialog.set_locale(Locale::new(language), cx);
        });
        // A hovered link's hint is translated text, so it follows the switch
        // in every open pane.
        prototype.refresh_link_open_hint(cx);
        // The toast stack translates its own close label, so it repaints too.
        prototype.ui.toast_center.update(cx, |_, cx| cx.notify());
        // The collapsed tabs read every label from the same locale, so they
        // repaint in the new language as well.
        prototype
            .ui
            .collapsed_tabs
            .view
            .update(cx, |_, cx| cx.notify());
        cx.notify();
    })
}

/// Subscribes the window to accepted Window Appearance edits.
///
/// The platform window's blur, the frame tints and the toast text all read the
/// new values in the next frame, which [`Prototype::sync_window_appearance`]
/// applies once instead of on every frame.
pub(super) fn subscribe_window_appearance(
    cx: &mut Context<Prototype>,
    config: &Entity<ConfigState>,
) -> Subscription {
    cx.subscribe(config, |prototype, _, _: &WindowAppearanceChanged, cx| {
        // A blur change leaves the theme id alone, but its view background
        // still has to become transparent or opaque again.
        prototype.reapply_view_palettes(cx);
    })
}
