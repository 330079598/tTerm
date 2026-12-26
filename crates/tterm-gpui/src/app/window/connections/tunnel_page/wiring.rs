//! Connects the Port Forwarding page to the title bar's tab strip.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_core::keymap::actions::KeymapActionId;
use tterm_ui::components::icons::WAYPOINTS;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::{BADGE_ID, OPEN_BUTTON_ID};
use crate::app::window::Prototype;
use crate::app::window::remote::remote_editor_tabs::FrontTab;
use crate::app_window::chrome::actions::action_button;
use crate::locale::Locale;

impl Prototype {
    /// The Waypoints entry that opens the page, which sits in the strip beside
    /// the tabs and before the transfer and broadcast triggers.
    pub(in crate::app::window) fn tunnel_page_button(
        &self,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let running = self.ui.tunnel_page.running_count(cx);
        let label = tunnel_button_label(self.ui.locale.read(cx), running);
        let hint = self.shortcut_hint(&label, KeymapActionId::TunnelsOpen);
        let theme = self.ui.theme;
        action_button(OPEN_BUTTON_ID, hint, WAYPOINTS, theme)
            .relative()
            .children(running_badge(running, theme))
            .on_click(cx.listener(|this, _, window, cx| {
                this.activate_front_tab(FrontTab::Tunnels, window, cx);
            }))
    }
}

/// The entry's accessible name: the page title, plus the running count when
/// at least one tunnel is up, exactly as `useTitleBarPages` builds it.
pub(super) fn tunnel_button_label(locale: &Locale, running: usize) -> String {
    let title = locale.text(keys::tunnels::TITLE).unwrap_or_else(|error| {
        eprintln!("tterm-gpui: failed to translate the tunnels title: {error}");
        keys::tunnels::TITLE.as_str().to_string()
    });
    if running == 0 {
        return title;
    }
    let arguments = [
        ("title", ArgumentValue::Text(&title)),
        ("count", ArgumentValue::Number(running as f64)),
    ];
    let request = TranslationRequest::new(keys::tunnels::RUNNING_COUNT_LABEL).arguments(&arguments);
    match locale.translate(request) {
        Ok(label) => label,
        Err(error) => {
            eprintln!("tterm-gpui: failed to translate the tunnels button label: {error}");
            title
        }
    }
}

/// The count React draws in `.tunnels-running-badge`, or nothing at zero.
fn running_badge(running: usize, theme: Theme) -> Option<Div> {
    if running == 0 {
        return None;
    }
    let colors = theme.colors;
    Some(
        div()
            .debug_selector(|| BADGE_ID.to_string())
            .absolute()
            .top(px(2.0))
            .right(px(2.0))
            .min_w(px(12.0))
            .h(px(12.0))
            .px(px(3.0))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(colors.primary, 1.0))
            .text_color(hsla(colors.primary_foreground, 1.0))
            .text_size(px(8.0))
            .line_height(px(12.0))
            .child(badge_text(running)),
    )
}

/// Tauri caps the badge at `99+` so it never widens past the hit area.
fn badge_text(running: usize) -> String {
    if running > 99 {
        "99+".to_string()
    } else {
        running.to_string()
    }
}

#[cfg(test)]
mod tests {
    use tterm_core::i18n::language::Language;

    use super::{badge_text, tunnel_button_label};
    use crate::locale::Locale;

    #[test]
    fn the_button_label_names_the_running_tunnels() {
        for (language, title, one, two) in [
            (
                Language::En,
                "Port Forwarding",
                "Port Forwarding (1 running)",
                "Port Forwarding (2 running)",
            ),
            (
                Language::Zh,
                "端口转发",
                "端口转发（1 个运行中）",
                "端口转发（2 个运行中）",
            ),
        ] {
            let locale = Locale::new(language);
            assert_eq!(tunnel_button_label(&locale, 0), title);
            assert_eq!(tunnel_button_label(&locale, 1), one);
            assert_eq!(tunnel_button_label(&locale, 2), two);
        }
    }

    #[test]
    fn the_badge_caps_at_ninety_nine() {
        assert_eq!(badge_text(1), "1");
        assert_eq!(badge_text(99), "99");
        assert_eq!(badge_text(100), "99+");
    }
}
