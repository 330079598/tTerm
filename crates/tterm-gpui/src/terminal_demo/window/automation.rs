//! The debug automation readback and capture entry points.
//!
//! The visual-acceptance capture drives the production window through the
//! same open paths the user takes. It is compiled only into the debug
//! automation build, so the methods below exist in no shipping binary.

use gpui_kit::{App, Context, Window};
use tterm_core::i18n::language::Language;

use super::Prototype;

impl Prototype {
    /// Switches the shared locale for this session only. Persisting the
    /// choice stays with the configuration settings (P3-02).
    pub(super) fn set_language(&mut self, language: Language, cx: &mut Context<Self>) {
        self.ui
            .locale
            .update(cx, |locale, cx| locale.set_language(language, cx));
        cx.notify();
    }
    #[cfg(all(feature = "automation", debug_assertions))]
    pub(in crate::terminal_demo) fn automation_state(&self, cx: &App) -> String {
        format!("title={}", self.logical_window_title(cx))
    }

    /// Opens the production saved-connections route for the capture.
    #[cfg(all(feature = "automation", debug_assertions))]
    pub(in crate::terminal_demo) fn capture_open_profiles(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_saved_connections(window, cx);
    }

    /// Opens the production settings page for the capture.
    ///
    /// This uses the page's own open path, so the capture does not depend on
    /// the route's private helper while the route is being split out.
    #[cfg(all(feature = "automation", debug_assertions))]
    pub(in crate::terminal_demo) fn capture_open_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_settings(window, cx);
    }

    /// The state the visual-acceptance capture polls between actions.
    ///
    /// It is compiled only into the debug automation build and only reads
    /// booleans and counts, so the capture can wait for the production views
    /// instead of sleeping for a fixed time.
    #[cfg(all(feature = "automation", debug_assertions))]
    pub(in crate::terminal_demo) fn capture_state(&self, cx: &App) -> String {
        let (profiles_open, profiles_loading, profiles_count) =
            self.ui.saved_connections.read(cx).capture_state(cx);
        format!(
            "settings_tab_open={}\nsettings_open={}\nsettings_fonts_loaded={}\nprofiles_open={profiles_open}\nprofiles_loading={profiles_loading}\nprofiles_count={profiles_count}\n",
            self.settings_tab_open,
            self.settings_open,
            self.ui.settings_page.read(cx).capture_fonts_loaded(cx)
        )
    }

    /// The automation endpoint's explicit fixture shutdown. Production close
    /// entries use [`Self::handle_close_requested`]; captured fixtures keep
    /// this direct final-save gate so they can end without a confirmation.
    #[cfg(all(feature = "automation", debug_assertions))]
    pub(in crate::terminal_demo) fn request_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_close(window, cx);
    }
}
