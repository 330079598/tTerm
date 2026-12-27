//! Applies the shared config terminal options to every pane, new and existing.
//!
//! The font, cursor style, page padding and clipboard rules live in the strict
//! config file. A pane reads them from the committed [`ConfigState`] snapshot
//! when it is created, and an open pane follows the [`TerminalFontChanged`] event,
//! which is emitted only after the file accepted the values and the snapshot was
//! updated. A failed save therefore leaves every PTY, grid and row cache alone,
//! and an unsaved draft never reaches a pane or a paste already waiting for an
//! answer.
//!
//! The font reaches a pane through
//! [`tterm_terminal_view::view::TerminalView::set_font`], which re-measures the cell,
//! asks the session to resize its PTY and drops the cached rows without
//! touching the model, its scrollback or the session identity. Padding goes
//! through [`tterm_terminal_view::view::TerminalView::set_padding`], which refits only
//! the content rectangle. Clipboard rules go through
//! [`tterm_terminal_view::view::TerminalView::set_clipboard_options`] and the paste
//! controller's confirmation field; neither drops a pending paste or moves its
//! delivery to whichever pane has focus. The cursor shape is the model's
//! default, so a live DECSCUSR override and a hidden cursor still win; resetting
//! the cursor returns to the configured shape. An unchanged value is a no-op, so
//! repeating a commit cannot double-resize a PTY.
//!
//! [`ConfigState`]: crate::config_state::ConfigState

use gpui_kit::{App, Context, Subscription};
use tterm_terminal::snapshot::CursorShape;
use tterm_terminal_view::view::font::{FontSet, TerminalFont};
use tterm_terminal_view::view::layout::TerminalPadding;
use tterm_terminal_view::view::smooth_cursor::{CursorAnimationConfig, SmoothCursorMode};

use crate::config_state::TerminalFontChanged;

use super::super::{Prototype, TabFactory};

/// One press of a zoom chord, matching `useTerminalFontZoom.ts`.
pub(in crate::app::window) const FONT_ZOOM_STEP: i32 = 1;
/// The smallest font the zoom chords reach, from `TERMINAL_FONT_SIZE_RANGE`.
const FONT_ZOOM_MIN: i32 = 6;
/// The largest font the zoom chords reach, from `TERMINAL_FONT_SIZE_RANGE`.
const FONT_ZOOM_MAX: i32 = 72;

impl TabFactory {
    /// The font a pane opened now starts with.
    ///
    /// The chain is the config's CSS `font-family` list; the installed family
    /// is resolved when the first frame measures the grid, so a missing font
    /// falls back down the chain instead of loading the proportional UI font.
    /// The size carries the runtime zoom, so a tab opened after a zoom chord
    /// matches the panes already on screen.
    pub(in crate::app::window) fn shared_font(&self, cx: &App) -> TerminalFont {
        let config = self.config.read(cx).config();
        TerminalFont {
            line_height: config.terminal_line_height as f32,
            letter_spacing: f32::from(config.terminal_letter_spacing),
            ..TerminalFont::from_shared(&config.font_family, self.zoomed_size(config.font_size))
        }
    }

    /// The single installed family the command surfaces edit in.
    ///
    /// GPUI takes one family name, not a CSS `font-family` list. Passing the
    /// saved chain verbatim makes GPUI look for a literal family containing
    /// the quotes and commas, fail, and drop the composer and broadcast
    /// fields onto the UI font. Resolving it the way the panes do keeps them
    /// on the same face as the terminals.
    pub(in crate::app::window) fn resolved_font_family(&self, cx: &App) -> String {
        let font = self.shared_font(cx);
        FontSet::resolve(&font, cx.text_system())
            .family()
            .to_owned()
    }

    /// The configured size plus the runtime zoom, clamped to the range the
    /// Tauri client's `TERMINAL_FONT_SIZE_RANGE` allows.
    fn zoomed_size(&self, configured: u16) -> u16 {
        (i32::from(configured) + self.font_zoom.get()).clamp(FONT_ZOOM_MIN, FONT_ZOOM_MAX) as u16
    }

    /// The page padding a pane opened now starts with.
    ///
    /// The top edge has no setting: the reference client has no top padding.
    pub(in crate::app::window) fn shared_padding(&self, cx: &App) -> TerminalPadding {
        let config = self.config.read(cx).config();
        TerminalPadding::new(
            config.terminal_padding_left_px,
            config.terminal_padding_right_px,
            config.terminal_padding_bottom_px,
        )
    }

    /// The shape a reset cursor returns to in a pane opened now.
    pub(in crate::app::window) fn shared_cursor_shape(&self, cx: &App) -> CursorShape {
        CursorShape::from_config(&self.config.read(cx).config().cursor_style)
    }

    /// Whether a reset cursor blinks by default in a pane opened now.
    pub(in crate::app::window) fn shared_cursor_blink(&self, cx: &App) -> bool {
        self.config.read(cx).config().cursor_blink
    }

    /// The smooth cursor movement a pane opened now starts with.
    pub(in crate::app::window) fn shared_cursor_animation(
        &self,
        cx: &App,
    ) -> CursorAnimationConfig {
        let config = self.config.read(cx).config();
        CursorAnimationConfig {
            mode: SmoothCursorMode::from_config(&config.cursor_smooth_animation),
            trail: config.cursor_trail,
        }
    }
}

impl Prototype {
    /// Applies one zoom step to every open pane without saving the size.
    ///
    /// The step is an offset from the configured size, so a settings change
    /// still lands while the window is zoomed. A press at either bound keeps
    /// the clamped size and is still consumed.
    pub(in crate::app::window) fn zoom_font(&mut self, step: i32, cx: &mut Context<Self>) {
        let configured = i32::from(self.factory.config.read(cx).config().font_size);
        let current =
            (configured + self.factory.font_zoom.get()).clamp(FONT_ZOOM_MIN, FONT_ZOOM_MAX);
        let next = (current + step).clamp(FONT_ZOOM_MIN, FONT_ZOOM_MAX);
        self.set_font_zoom(next - configured, cx);
    }

    /// Returns every open pane to the configured size.
    pub(in crate::app::window) fn reset_font_zoom(&mut self, cx: &mut Context<Self>) {
        self.set_font_zoom(0, cx);
    }

    /// Re-measures every open pane at the configured size plus `delta`.
    ///
    /// The saved configuration is untouched: the size only lives as long as
    /// the window. An unchanged offset is a no-op, so a press at a bound does
    /// not re-measure the grid or resize a PTY.
    fn set_font_zoom(&mut self, delta: i32, cx: &mut Context<Self>) {
        if delta == self.factory.font_zoom.get() {
            return;
        }
        self.factory.font_zoom.set(delta);
        let font = self.factory.shared_font(cx);
        for (_, tab) in self.tabs.ordered() {
            tab.view
                .update(cx, |view, cx| view.set_font(font.clone(), cx));
        }
    }

    /// Applies every committed terminal option change to the panes already open.
    ///
    /// The event carries the values the config file now holds, so a save that
    /// fails, is refused while another save is pending, or never happens
    /// cannot change a pane. New panes read the same snapshot in
    /// [`TabFactory::shared_font`], [`TabFactory::shared_padding`],
    /// [`TabFactory::shared_cursor_shape`], [`TabFactory::shared_cursor_blink`] and
    /// [`TabFactory::shared_cursor_animation`]; their open path also reads the
    /// clipboard fields from it, which keeps the two paths in agreement.
    pub(in crate::app::window) fn subscribe_shared_font(
        &self,
        cx: &mut Context<Self>,
    ) -> Subscription {
        let config = self.factory.config.clone();
        cx.subscribe(
            &config,
            |prototype, _, changed: &TerminalFontChanged, cx| {
                let font = prototype.factory.shared_font(cx);
                let family = prototype.factory.resolved_font_family(cx);
                let padding = prototype.factory.shared_padding(cx);
                let cursor = prototype.factory.shared_cursor_shape(cx);
                let cursor_blink = prototype.factory.shared_cursor_blink(cx);
                let cursor_animation = prototype.factory.shared_cursor_animation(cx);
                let saved = prototype.factory.config.read(cx).config();
                let keyboard = super::super::encoder_config(
                    cfg!(target_os = "macos"),
                    saved.mac_option_is_meta,
                );
                prototype
                    .factory
                    .sessions
                    .set_clipboard_write_enabled(saved.osc52_clipboard_write);
                prototype
                    .factory
                    .sessions
                    .set_command_marks_enabled(changed.command_marks);
                prototype.factory.keyboard = keyboard;
                prototype.factory.sessions.set_default_cursor_shape(cursor);
                prototype
                    .factory
                    .sessions
                    .set_default_cursor_blinking(cursor_blink);
                // The command surfaces edit commands in the same font as the
                // term, so a committed change reaches them too. They need the
                // resolved family, not the CSS chain, because GPUI names one
                // family at a time.
                if let Some(library) = prototype.log_library.clone() {
                    library.update(cx, |library, cx| {
                        library.set_font(family.clone(), font.line_height, cx);
                    });
                }
                prototype
                    .ui
                    .command_tools
                    .set_font_family(family.clone(), cx);
                prototype.ui.broadcast.manager.update(cx, |manager, cx| {
                    manager.set_font_family(family, cx);
                });
                for (_, tab) in prototype.tabs.ordered() {
                    tab.view.update(cx, |view, cx| {
                        view.set_keyboard_config(keyboard);
                        view.set_font(font.clone(), cx);
                        view.set_padding(padding, cx);
                        view.set_cursor_animation(cursor_animation, cx);
                        view.set_clipboard_options(
                            changed.copy_on_select,
                            changed.right_click_paste,
                        );
                        view.notify_settings_changed(cx);
                    });
                    if let Some(controller) = &tab.paste_controller {
                        controller.update(cx, |controller, _| {
                            controller.set_confirm_multiline(changed.confirm_multiline_paste);
                        });
                    }
                }
            },
        )
    }
}
