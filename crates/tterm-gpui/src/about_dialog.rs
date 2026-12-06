//! The About dialog: what the application is, its version and the open source
//! projects it is built on.
//!
//! The dialog is one window-level entity, so Escape handling and the focus it
//! gives back on close belong here instead of whichever view mounts it. The
//! third-party license texts are deliberately out of scope for this port: it
//! shows the acknowledgements and the repository link only, never a license
//! list.
//!
//! Every link goes through [`AboutUrlOpener`], so a test records the exact URL
//! a click asks for and never asks the machine to open a browser.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, FocusHandle, Image, ImageFormat, KeyDownEvent, SharedString,
    WeakEntity, Window,
};
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::services::AppServices;
use tterm_platform::open::OpenTargets;
use tterm_ui::tokens::theme::Theme;

use crate::locale::Locale;

mod projects;
mod view;

#[cfg(test)]
mod tests;

/// The dialog's scrim, the card and the controls a test looks up.
pub(crate) const OVERLAY_ID: &str = "about-dialog-overlay";
pub(crate) const DIALOG_ID: &str = "about-dialog";
pub(crate) const TRAP_ID: &str = "about-dialog-focus-trap";
pub(crate) const CLOSE_ID: &str = "about-dialog-close";
pub(crate) const GITHUB_ID: &str = "about-dialog-github";
pub(crate) const ERROR_ID: &str = "about-dialog-error";
/// One acknowledgement card's selector is this prefix and the project's index.
pub(crate) const ACKNOWLEDGEMENT_PREFIX: &str = "about-dialog-project-";

/// The application icon, embedded so a moved install directory still has art
/// for the dialog's header.
const ICON_PNG: &[u8] = include_bytes!("../../../src-tauri/icons/128x128.png");

/// An asynchronous URL open the dialog spawns on the UI thread.
pub(crate) type AboutUrlFuture<'a> = Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>>;

/// The system URL handler, as the dialog reaches it.
pub(crate) trait AboutUrlOpener: Send + Sync + 'static {
    /// Hands one URL to the system handler.
    fn open_url(&self, url: String) -> AboutUrlFuture<'_>;
}

/// The opener the application runs with.
pub(crate) struct PlatformUrlOpener {
    open: Arc<dyn OpenTargets>,
}

impl PlatformUrlOpener {
    /// Opens links through the platform's URL handler.
    pub(crate) fn new(open: Arc<dyn OpenTargets>) -> Self {
        Self { open }
    }
}

impl AboutUrlOpener for PlatformUrlOpener {
    fn open_url(&self, url: String) -> AboutUrlFuture<'_> {
        self.open.open_url(url)
    }
}

/// The opener of a preview without platform services, so a click reports why
/// nothing opened instead of doing nothing.
struct UnavailableUrlOpener;

impl AboutUrlOpener for UnavailableUrlOpener {
    fn open_url(&self, _url: String) -> AboutUrlFuture<'_> {
        Box::pin(async { Err("Opening links is unavailable in this preview.".to_string()) })
    }
}

/// The About modal and everything it keeps between frames.
pub(crate) struct AboutDialog {
    open: bool,
    theme: Theme,
    locale: Locale,
    version: SharedString,
    focus: FocusHandle,
    /// The focus the window had before the dialog opened, so closing it gives
    /// the keyboard back to whatever had it.
    return_focus: Option<FocusHandle>,
    url_opener: Arc<dyn AboutUrlOpener>,
    /// The decoded application icon; decoding it once keeps a repaint from
    /// rebuilding the same bytes every frame.
    icon: Arc<Image>,
    /// Why the last link failed, shown inside the dialog.
    error: Option<String>,
    /// The entity, so a click handler built without a context can reach it.
    this: WeakEntity<Self>,
}

impl AboutDialog {
    /// Creates the dialog over the shared services, ready to be opened.
    pub(crate) fn new(
        theme: Theme,
        locale: Locale,
        version: impl Into<SharedString>,
        services: Option<Arc<AppServices>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let url_opener: Arc<dyn AboutUrlOpener> = match &services {
            Some(services) => Arc::new(PlatformUrlOpener::new(Arc::clone(
                &services.shared.platform.open,
            ))),
            None => Arc::new(UnavailableUrlOpener),
        };
        Self::with_url_opener(theme, locale, version, url_opener, cx)
    }

    /// Creates the dialog over the opener a caller supplies, which a test uses
    /// so a click records its URL instead of opening it.
    pub(crate) fn with_url_opener(
        theme: Theme,
        locale: Locale,
        version: impl Into<SharedString>,
        url_opener: Arc<dyn AboutUrlOpener>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            open: false,
            theme,
            locale,
            version: version.into(),
            focus: cx.focus_handle(),
            return_focus: None,
            url_opener,
            icon: Arc::new(Image::from_bytes(ImageFormat::Png, ICON_PNG.to_vec())),
            error: None,
            this: cx.entity().downgrade(),
        }
    }

    /// Shows the dialog above the window and takes the keyboard.
    pub(crate) fn open(
        &mut self,
        return_focus: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open = true;
        self.error = None;
        self.return_focus = return_focus;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Hides the dialog and gives the keyboard back where it came from.
    pub(crate) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.open = false;
        self.error = None;
        if let Some(focus) = self.return_focus.take() {
            focus.focus(window, cx);
        }
        cx.notify();
    }

    /// Whether the dialog is on screen.
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    /// Replaces the palette the dialog paints with.
    pub(crate) fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    /// Replaces the language the dialog renders in.
    pub(crate) fn set_locale(&mut self, locale: Locale, cx: &mut Context<Self>) {
        if self.locale.language() == locale.language() {
            return;
        }
        self.locale = locale;
        cx.notify();
    }

    /// Handles one key while the dialog is open.
    ///
    /// Escape closes the dialog; every other key is swallowed so a shortcut
    /// cannot reach the view underneath. Returns whether the key was consumed,
    /// which is false only while the dialog is closed.
    pub(crate) fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.open {
            return false;
        }
        if event.keystroke.key.as_str() == "escape" {
            self.close(window, cx);
        }
        true
    }

    /// The dialog's own focus handle, which a test reads to prove the keyboard
    /// lands inside the dialog while it is open.
    #[cfg(test)]
    pub(crate) fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// The reason the last link failed, once a click produced one.
    #[cfg(test)]
    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// One catalogue label in the dialog's language.
    fn text(&self, key: TranslationKey) -> String {
        self.locale.text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate an about label: {error}");
            key.as_str().to_string()
        })
    }

    /// One catalogue label with its interpolation arguments filled in.
    fn text_args(&self, key: TranslationKey, arguments: &[(&str, ArgumentValue<'_>)]) -> String {
        self.locale
            .translate(TranslationRequest::new(key).arguments(arguments))
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate an about label: {error}");
                key.as_str().to_string()
            })
    }

    /// Hands one URL to the opener and reports a failure inside the dialog.
    fn launch_url(&mut self, url: &'static str, cx: &mut Context<Self>) {
        self.error = None;
        let opener = Arc::clone(&self.url_opener);
        cx.spawn(async move |dialog, cx| {
            let result = opener.open_url(url.to_string()).await;
            let _ = dialog.update(cx, |dialog, cx| {
                if let Err(error) = result {
                    dialog.error = Some(error);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
