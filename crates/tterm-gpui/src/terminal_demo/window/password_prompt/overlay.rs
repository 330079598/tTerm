//! The key, the stars and the Caps Lock warning beside the cursor.
//!
//! Ported from `PasswordFeedbackOverlay.tsx`. The overlay sits over the
//! term and lets every click through: it is client chrome, never term content and never
//! anything the remote sees.

use std::time::Instant;

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, div, px};
use tterm_core::i18n::keys;
use tterm_terminal_view::view::cursor_box::CursorCellBox;
use tterm_ui::components::icons::{ARROW_BIG_UP_DASH, KEY_ROUND, icon};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::Prototype;
use super::layout::{FeedbackLayout, after_cursor, feedback_layout};

impl Prototype {
    /// The feedback beside the cursor, when a password prompt waits.
    pub(in crate::terminal_demo::window) fn password_feedback_overlay(
        &self,
        tab_id: usize,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let tab = self.tabs.get(tab_id)?;
        if !tab.password_prompt.has_prompt() {
            return None;
        }
        let cursor = after_cursor(tab.view.read(cx).cursor_cell_box()?);
        let now = Instant::now();
        let notice = tab
            .password_prompt
            .notice_active(now)
            .then(|| self.saved_password_cursor_notice(cx));
        let layout = feedback_layout(cursor, tab.password_prompt.typed_marks(), notice.as_deref());
        Some(feedback_overlay(
            cursor,
            &layout,
            tab.password_prompt.caps_lock(),
            self.ui.theme,
        ))
    }

    /// The words that Caps Lock is on, in the window's language.
    fn saved_password_cursor_notice(&self, cx: &gpui_kit::App) -> String {
        let key = keys::connection::COMMON_CAPS_LOCK_ON;
        self.ui.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate the Caps Lock notice: {error}");
            key.as_str().to_string()
        })
    }
}

/// The absolutely positioned feedback element.
pub(super) fn feedback_overlay(
    cursor: CursorCellBox,
    layout: &FeedbackLayout,
    caps_lock: bool,
    theme: Theme,
) -> Div {
    let warning = hsla(theme.colors.warning, 1.0);
    let muted = hsla(theme.colors.muted_foreground, 1.0);
    let icon_color = if caps_lock || layout.notice {
        warning
    } else {
        muted
    };
    let text_color = if layout.notice { warning } else { muted };
    let icon_target = (cursor.cell_height * 0.75).min(cursor.cell_width * 1.6);
    let icon_size = icon_target.round().max(6.0);
    let width = layout.cells as f32 * cursor.cell_width;
    let mut chip = div()
        .debug_selector(|| {
            if layout.floating {
                "password-feedback-overlay-floating".to_string()
            } else {
                "password-feedback-overlay".to_string()
            }
        })
        .absolute()
        .left(px(layout.left))
        .top(px(layout.top))
        .h(px(cursor.cell_height))
        .flex()
        .items_center()
        .gap(px(4.0))
        .overflow_hidden()
        .text_color(text_color);
    if layout.floating {
        chip = chip
            .w(px(width))
            .px(px(cursor.cell_width / 2.0))
            .rounded(px(4.0))
            .border(px(1.0))
            .border_color(hsla(theme.colors.border, 1.0))
            .bg(hsla(theme.colors.card, 1.0));
    } else {
        chip = chip.max_w(px(width));
    }
    let icon_data = if caps_lock {
        ARROW_BIG_UP_DASH
    } else {
        KEY_ROUND
    };
    chip = chip.child(
        div()
            .debug_selector(|| {
                if caps_lock {
                    "password-feedback-caps-lock".to_string()
                } else {
                    "password-feedback-key".to_string()
                }
            })
            .flex_shrink_0()
            .child(icon(icon_data, icon_color, icon_size)),
    );
    if !layout.text.is_empty() {
        chip = chip.child(
            div()
                .debug_selector(|| "password-feedback-text".to_string())
                .text_size(px(cursor.cell_height * 0.8))
                .line_height(px(cursor.cell_height))
                .child(layout.text.clone()),
        );
    }
    chip
}
