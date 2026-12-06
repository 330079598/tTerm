//! The tab rename dialog and the title precedence a rename changes.
//!
//! A tab's title has two sources: the shell's OSC title and the name the user
//! gave it. Renaming marks the tab as named by hand, so the OSC title no
//! longer replaces it; "Use automatic name" drops that mark again.

use gpui_kit::base::FocusTrapElement;
use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, KeyDownEvent, MouseButton, Role, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::workspace::tab::TabType;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::dialog::presentation::OVERLAY_OPACITY;
use tterm_ui::components::input::{InputOptions, input as text_input};
use tterm_ui::tokens::gpui::hsla;

use super::tab_actions::TabRenameDialog;
use super::{Prototype, WindowTab};

/// The dialog's root, which the window tests look for.
pub(super) const RENAME_DIALOG_ID: &str = "tab-rename-dialog";
/// The name field.
pub(super) const RENAME_INPUT_ID: &str = "tab-rename-input";
/// The button that renames the tab.
pub(super) const RENAME_CONFIRM_ID: &str = "tab-rename-confirm";
/// The button that closes the dialog without renaming.
pub(super) const RENAME_CANCEL_ID: &str = "tab-rename-cancel";
/// The button that drops the name and follows the shell again.
pub(super) const RENAME_AUTO_ID: &str = "tab-rename-auto-title";

const TRAP_ID: &str = "tab-rename-focus-trap";
const DIALOG_WIDTH: f32 = 380.0;
const DIALOG_PADDING: f32 = 20.0;
const DIALOG_RADIUS: f32 = 8.0;

impl WindowTab {
    /// Whether the user named this tab, so its title outranks the shell's.
    ///
    /// A tab that follows its shell keeps `autoTitle`, and a tab nobody named
    /// has no saved title at all.
    pub(super) fn has_custom_title(&self) -> bool {
        self.custom_title
            && !self.saved.title.trim().is_empty()
            && self.saved.auto_title != Some(true)
    }
}

impl Prototype {
    /// Opens the rename dialog over the tab `tab`.
    ///
    /// Returns whether the dialog opened; a page tab has no title to rename.
    pub(super) fn open_tab_rename(
        &mut self,
        tab: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.ui.lifecycle.rename.is_some() {
            return true;
        }
        let Some(current) = self
            .tabs
            .get(tab)
            .map(|entry| entry.display_title(self.ui.locale.read(cx)))
        else {
            return false;
        };
        let placeholder = current.clone();
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(current.clone(), window, cx);
            input.set_placeholder(placeholder, window, cx);
            // Typing replaces the old name instead of appending to it.
            input.select_all(window, cx);
            input
        });
        let restore_focus = window.focused(cx);
        self.ui.lifecycle.rename = Some(TabRenameDialog {
            tab,
            original: current,
            input: input.clone(),
            focus: cx.focus_handle(),
            restore_focus,
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
        true
    }

    /// Sets the name the user typed and closes the dialog.
    ///
    /// A blank name, or one the tab already shows, leaves the tab as it was.
    fn confirm_tab_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.ui.lifecycle.rename.as_ref() else {
            return;
        };
        let tab = dialog.tab;
        let original = dialog.original.clone();
        let name = dialog.input.read(cx).value().trim().to_string();
        self.close_tab_rename(window, cx);
        if name.is_empty() || name == original {
            return;
        }
        let Some(entry) = self.tabs.get_mut(tab) else {
            return;
        };
        entry.saved.set_title(name);
        entry.saved.set_auto_title(None);
        entry.saved.set_duplicate_base_title(None);
        entry.custom_title = true;
        self.mark_workspace_dirty(cx);
        cx.notify();
    }

    /// Drops the user's name so the tab follows its shell again.
    ///
    /// Only a local terminal tab can be named after the program it runs; an
    /// SSH tab keeps the connection's name.
    fn use_automatic_tab_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.ui.lifecycle.rename.as_ref() else {
            return;
        };
        let tab = dialog.tab;
        self.close_tab_rename(window, cx);
        let Some(entry) = self.tabs.get_mut(tab) else {
            return;
        };
        if entry.saved.tab_type != TabType::Terminal || !entry.has_custom_title() {
            return;
        }
        entry.saved.set_title(String::new());
        entry.saved.set_auto_title(Some(true));
        entry.saved.set_duplicate_base_title(None);
        entry.custom_title = false;
        self.mark_workspace_dirty(cx);
        cx.notify();
    }

    /// Closes the dialog and returns the keyboard to the pane that had it.
    pub(super) fn close_tab_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.ui.lifecycle.rename.take() else {
            return;
        };
        let restore = dialog.restore_focus.or_else(|| {
            let tab = self
                .tabs
                .get(dialog.tab)
                .unwrap_or_else(|| self.tabs.active());
            Some(tab.view.read(cx).focus_handle())
        });
        if let Some(focus) = restore {
            focus.focus(window, cx);
        }
        cx.notify();
    }

    /// Escape cancels the rename and Enter applies it; every other key
    /// belongs to the name field.
    pub(super) fn tab_rename_modal_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.ui.lifecycle.rename.is_none() {
            return false;
        }
        match event.keystroke.key.as_str() {
            "escape" => {
                window.prevent_default();
                cx.stop_propagation();
                self.close_tab_rename(window, cx);
                true
            }
            "enter" => {
                window.prevent_default();
                cx.stop_propagation();
                self.confirm_tab_rename(window, cx);
                true
            }
            _ => false,
        }
    }

    /// The dialog, while one is open.
    pub(super) fn tab_rename_overlay(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let theme = self.ui.theme;
        let colors = theme.colors;
        let (field, focus, tab) = {
            let dialog = self.ui.lifecycle.rename.as_ref()?;
            (dialog.input.clone(), dialog.focus.clone(), dialog.tab)
        };
        let title = self.rename_text(keys::window::RENAME_TITLE, cx);
        let label = self.rename_text(keys::window::RENAME_NEW_NAME, cx);
        let cancel_label = self.rename_text(keys::window::RENAME_CANCEL, cx);
        let confirm_label = self.rename_text(keys::window::RENAME_CONFIRM, cx);
        let auto_label = self.rename_text(keys::window::RENAME_USE_AUTO_TITLE, cx);
        let show_auto = self.tabs.get(tab).is_some_and(|entry| {
            entry.saved.tab_type == TabType::Terminal && entry.has_custom_title()
        });
        let empty = field.read(cx).value().trim().is_empty();

        let cancel = button(
            RENAME_CANCEL_ID,
            cancel_label.clone(),
            Variant::Outline,
            ButtonSize::Default,
            ButtonState::default(),
            theme,
        )
        .debug_selector(|| RENAME_CANCEL_ID.to_string())
        .role(Role::Button)
        .aria_label(cancel_label)
        .on_click(cx.listener(|this, _, window, cx| {
            this.close_tab_rename(window, cx);
        }));
        let confirm = button(
            RENAME_CONFIRM_ID,
            confirm_label.clone(),
            Variant::Default,
            ButtonSize::Default,
            ButtonState {
                disabled: empty,
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(|| RENAME_CONFIRM_ID.to_string())
        .role(Role::Button)
        .aria_label(confirm_label)
        .on_click(cx.listener(|this, _, window, cx| {
            this.confirm_tab_rename(window, cx);
        }));
        let mut footer = div().flex().items_center().gap(px(8.0));
        if show_auto {
            footer = footer.child(
                button(
                    RENAME_AUTO_ID,
                    auto_label.clone(),
                    Variant::Ghost,
                    ButtonSize::Sm,
                    ButtonState::default(),
                    theme,
                )
                .debug_selector(|| RENAME_AUTO_ID.to_string())
                .role(Role::Button)
                .aria_label(auto_label)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.use_automatic_tab_title(window, cx);
                })),
            );
        }
        footer = footer.child(div().flex_1()).child(cancel).child(confirm);

        let card = div()
            .id(RENAME_DIALOG_ID)
            .debug_selector(|| RENAME_DIALOG_ID.to_string())
            .role(Role::Dialog)
            .aria_label(title.clone())
            .w(px(DIALOG_WIDTH))
            .p(px(DIALOG_PADDING))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .rounded(px(DIALOG_RADIUS))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .bg(hsla(colors.background, 1.0))
            .text_color(hsla(colors.foreground, 1.0))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .text_size(px(16.0))
                    .font_weight(gpui_kit::FontWeight(600.0))
                    .child(title),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .child(label),
                    )
                    .child(
                        div()
                            .id(RENAME_INPUT_ID)
                            .debug_selector(|| RENAME_INPUT_ID.to_string())
                            .w_full()
                            .child(text_input(
                                &field,
                                InputOptions {
                                    theme: Some(theme),
                                    ..InputOptions::default()
                                },
                            )),
                    ),
            )
            .child(footer);
        let trapped = card.focus_trap(TRAP_ID, &focus);
        Some(
            div()
                .id("tab-rename-overlay")
                .debug_selector(|| "tab-rename-overlay".to_string())
                .absolute()
                .inset_0()
                .occlude()
                .bg(hsla(colors.background, 1.0).opacity(OVERLAY_OPACITY))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_tab_rename(window, cx)),
                )
                .child(trapped)
                .into_any_element(),
        )
    }

    fn rename_text(&self, key: TranslationKey, cx: &App) -> String {
        self.ui.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a rename label: {error}");
            key.as_str().to_string()
        })
    }
}
