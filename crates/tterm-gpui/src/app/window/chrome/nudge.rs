//! Brief feedback when a tab shortcut has no destination.
//!
//! The flash belongs to whichever tab is actually in front: a session card, a
//! remote file editor, or one of the singleton page tabs. Every route stores
//! the same front-tab identity, so a session and an editor that happen to
//! share a numeric key never flash each other.

use std::time::{Duration, Instant};

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Window, div, px};
use tterm_ui::tokens::gpui::hsla;

use super::super::Prototype;
use crate::app::window::remote::remote_editor_tabs::FrontTab;

const FLASH: Duration = Duration::from_millis(340);

/// The debug selector a page tab's flash paints.
pub(in crate::app::window) const FLASH_ID: &str = "tab-nudge-flash";

/// The debug selector an editor tab's flash paints.
pub(in crate::app::window) fn editor_flash_id(id: usize) -> String {
    format!("remote-editor-nudge-flash-{id}")
}

/// The flash one tab paints this frame, and the tab it belongs to.
pub(in crate::app::window) struct TabFlash {
    target: FrontTab,
    overlay: Option<Div>,
}

impl TabFlash {
    /// Takes the overlay for `tab`, so exactly one card paints it.
    pub(in crate::app::window) fn take_for(&mut self, tab: FrontTab) -> Option<Div> {
        if self.target != tab {
            return None;
        }
        self.overlay.take()
    }
}

impl Prototype {
    /// Flashes the tab in front, so a chord that changed nothing still shows
    /// it was received.
    pub(in crate::app::window) fn nudge_active_tab(&mut self, cx: &mut Context<Self>) {
        self.nudge = Some((self.front_tab(), Instant::now()));
        cx.notify();
    }

    /// Drops any running flash, so leaving and returning to a tab does not
    /// replay feedback the user already saw.
    pub(in crate::app::window) fn clear_tab_flash(&mut self) {
        self.nudge = None;
    }

    /// The flash a shortcut started, while the tab it named is still front.
    pub(in crate::app::window) fn tab_flash(
        &mut self,
        window: &Window,
        now: Instant,
    ) -> Option<TabFlash> {
        let (target, start) = self.nudge?;
        let elapsed = now.saturating_duration_since(start);
        if elapsed >= FLASH || self.front_tab() != target {
            self.nudge = None;
            return None;
        }
        let overlay = match target {
            FrontTab::RemoteEditor(id) => self
                .flash_overlay(window, elapsed)
                .debug_selector(move || editor_flash_id(id)),
            FrontTab::Session(_) => self.flash_overlay(window, elapsed),
            // The settings tests look the page flash up by this selector, and
            // the two page tabs can only take it one at a time.
            FrontTab::Tunnels | FrontTab::Settings => self
                .flash_overlay(window, elapsed)
                .debug_selector(|| FLASH_ID.to_string()),
        };
        Some(TabFlash {
            target,
            overlay: Some(overlay),
        })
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
