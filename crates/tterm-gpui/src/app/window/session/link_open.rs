//! Opens a terminal pane's links through the platform's URL handler.
//!
//! A modifier-click and the pane's context menu share one path: the URI goes to
//! the system handler off the UI thread, and a failure reaches the user as a
//! destructive toast. §6.5 of the terminal design requires that notice, because
//! a link that silently does nothing looks like a missed click.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{App, Context, Entity, SharedString};

use tterm_core::i18n::keys;
use tterm_core::services::AppServices;
use tterm_terminal_view::view::link::LinkOpenHandler;
use tterm_ui::components::toast::ToastVariant;

use super::super::Prototype;
use super::super::chrome::toast::ToastCenter;
use super::context_menu::LinkOpener;
use crate::locale::Locale;

/// Opens one URI in the platform's handler, off the UI thread.
pub(in crate::app::window) type Opener = Rc<dyn Fn(String, &mut App)>;

/// Builds the opener every pane of one window shares.
///
/// The task owns its copies of the services, the toast stack and the locale,
/// so a URL still opens after its pane closed; only the failure notice needs
/// the window to still exist.
pub(in crate::app::window) fn opener(
    services: Arc<AppServices>,
    toast_center: Entity<ToastCenter>,
    locale: Entity<Locale>,
) -> Opener {
    Rc::new(move |uri, cx| {
        let open = Arc::clone(&services.shared.platform.open);
        let toast_center = toast_center.clone();
        let locale = locale.clone();
        cx.spawn(async move |cx| {
            let Err(error) = open.open_url(uri).await else {
                return;
            };
            toast_center.update(cx, |center, cx| {
                let title = locale
                    .read(cx)
                    .text(keys::tunnels::OPEN_FAILED)
                    .unwrap_or_else(|_| keys::tunnels::OPEN_FAILED.as_str().to_string());
                center.push(ToastVariant::Destructive, title, Some(error), cx);
            });
        })
        .detach();
    })
}

/// The view's handler, which opens the link its click landed on.
pub(in crate::app::window) fn view_handler(opener: &Opener) -> LinkOpenHandler {
    let opener = Rc::clone(opener);
    Rc::new(move |uri, _window, cx| opener(uri, cx))
}

/// The context menu's handler: the menu reports a window the opener ignores.
pub(in crate::app::window) fn menu_handler(opener: &Opener) -> LinkOpener {
    let opener = Rc::clone(opener);
    Rc::new(move |uri, _window, cx| opener(uri, cx))
}

/// The translated platform hint a hovered link shows.
pub(in crate::app::window) fn hint(locale: &Locale) -> SharedString {
    let key = if cfg!(target_os = "macos") {
        keys::TERMINAL_CONTEXT_LINK_HINT_CMD
    } else {
        keys::TERMINAL_CONTEXT_LINK_HINT_CTRL
    };
    locale
        .text(key)
        .unwrap_or_else(|_| key.as_str().to_string())
        .into()
}

impl Prototype {
    /// Pushes the platform's "open link" hint into every open pane.
    ///
    /// The hint is a translated label, so a language switch has to reach the
    /// panes that were built in the previous one.
    pub(in crate::app::window) fn refresh_link_open_hint(&self, cx: &mut Context<Self>) {
        let hint = hint(self.ui.locale.read(cx));
        for (_, tab) in self.tabs.ordered() {
            tab.view
                .update(cx, |view, cx| view.set_link_open_hint(hint.clone(), cx));
        }
    }
}
