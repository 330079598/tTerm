//! Brief feedback when a tab shortcut has no destination.
//!
//! The flash belongs to whichever tab is active: a session card, or one of
//! the singleton page tabs when Port Forwarding or Settings owns the window.

use std::time::{Duration, Instant};

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Window, div, px};
use tterm_ui::tokens::gpui::hsla;

use super::Prototype;

const FLASH: Duration = Duration::from_millis(340);

/// The debug selector the tests use to see that a nudge is painted.
pub(super) const FLASH_ID: &str = "tab-nudge-flash";

/// A singleton page tab that can own the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PageTab {
    Tunnels,
    Settings,
}

/// The flash each page tab paints this frame; at most one is set.
#[derive(Default)]
pub(super) struct PageTabFlashes {
    pub tunnels: Option<Div>,
    pub settings: Option<Div>,
}

impl Prototype {
    /// Flashes the active tab, so a chord that changed nothing still shows it
    /// was received.
    pub(super) fn nudge_active_tab(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        if let Some(page) = self.active_page_tab() {
            self.page_nudge = Some((page, now));
        } else {
            self.nudge = Some((self.tabs.active_id(), now));
        }
        cx.notify();
    }

    /// The page tab that owns the window, if a page does.
    fn active_page_tab(&self) -> Option<PageTab> {
        if self.settings_is_open() {
            Some(PageTab::Settings)
        } else if self.tunnel_page_is_open() {
            Some(PageTab::Tunnels)
        } else {
            None
        }
    }

    pub(super) fn tab_flash(&mut self, window: &Window, now: Instant) -> Option<Div> {
        let (id, start) = self.nudge?;
        let elapsed = now.saturating_duration_since(start);
        if elapsed >= FLASH || self.tabs.active_id() != id {
            self.nudge = None;
            return None;
        }
        Some(self.flash_overlay(window, elapsed))
    }

    /// The flash for the active page tab, while its nudge is still running.
    pub(super) fn page_tab_flashes(&mut self, window: &Window, now: Instant) -> PageTabFlashes {
        let mut flashes = PageTabFlashes::default();
        let Some((page, start)) = self.page_nudge else {
            return flashes;
        };
        let elapsed = now.saturating_duration_since(start);
        if elapsed >= FLASH || self.active_page_tab() != Some(page) {
            self.page_nudge = None;
            return flashes;
        }
        let flash = Some(
            self.flash_overlay(window, elapsed)
                .debug_selector(|| FLASH_ID.to_string()),
        );
        match page {
            PageTab::Tunnels => flashes.tunnels = flash,
            PageTab::Settings => flashes.settings = flash,
        }
        flashes
    }

    fn flash_overlay(&self, window: &Window, elapsed: Duration) -> Div {
        let opacity = (1. - elapsed.as_secs_f32() / FLASH.as_secs_f32()).powi(3);
        let color = self.ui.theme.colors.tab_active_border;
        window.request_animation_frame();
        div()
            .absolute()
            .inset_0()
            .rounded(px(5.))
            .bg(hsla(color, 0.24 * opacity))
            .border_1()
            .border_color(hsla(color, 0.7 * opacity))
    }
}
