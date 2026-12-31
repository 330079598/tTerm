//! The tab rename dialog and the title precedence a rename changes.
//!
//! A manual name takes precedence over the shell's directory and running
//! command until the user chooses "Use automatic name".

use std::rc::Rc;

use gpui_kit::base::FocusTrapElement;
use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, KeyDownEvent, MouseButton, Role, SharedString, Window,
    div, px,
};
use tterm_core::config::tab_icons::TabIconConfig as SavedTabIconConfig;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::workspace::tab::{Tab, TabType, is_session_tab};
use tterm_core::workspace::tab_icons::{TabIconConfig, TabIconStyle, inherited_tab_icon};
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{PENCIL, X, icon};
use tterm_ui::components::input::{InputOptions, input as text_input};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::surface::{
    modal_border, modal_foreground, modal_max_height, modal_scrim, modal_shadow, modal_surface,
    modal_width,
};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use crate::app::window::tabs::tab_actions::TabRenameDialog;
use crate::app::window::{Prototype, WindowTab};
use crate::tab_icon_picker::{TabIconChangeHandler, TabIconPicker, TabIconPickerProps};

/// The dialog's root, which the window tests look for.
pub(in crate::app::window) const RENAME_DIALOG_ID: &str = "tab-rename-dialog";
/// The name field.
pub(in crate::app::window) const RENAME_INPUT_ID: &str = "tab-rename-input";
/// The button that renames the tab.
pub(in crate::app::window) const RENAME_CONFIRM_ID: &str = "tab-rename-confirm";
/// The button that closes the dialog without renaming.
pub(in crate::app::window) const RENAME_CANCEL_ID: &str = "tab-rename-cancel";
/// The top-right cross that dismisses the dialog, as `DialogContent` draws it.
pub(in crate::app::window) const RENAME_CLOSE_ID: &str = "tab-rename-close";
/// The button that drops the name and follows the shell again.
pub(in crate::app::window) const RENAME_AUTO_ID: &str = "tab-rename-auto-title";
/// The picker's prefix, which every option's debug selector starts with.
pub(in crate::app::window) const RENAME_ICON_PREFIX: &str = "tab-rename-icon";
/// The box the picker scrolls in, so a tall picker still fits the dialog.
pub(in crate::app::window) const RENAME_ICON_AREA_ID: &str = "tab-rename-icon-area";
/// The hint that every tab of a saved connection shares the icon.
pub(in crate::app::window) const RENAME_ICON_SHARED_ID: &str = "tab-rename-icon-shared";

const TRAP_ID: &str = "tab-rename-focus-trap";
const DIALOG_WIDTH: f32 = 380.0;
/// The width the dialog takes while the icon picker shows (`sm:max-w-md`
/// against `sm:max-w-sm` in `RenameDialog.tsx`).
const DIALOG_WIDTH_WITH_ICONS: f32 = 448.0;
/// The height the picker may take before it scrolls inside the dialog.
const ICON_AREA_MAX_HEIGHT: f32 = 280.0;
const DIALOG_PADDING: f32 = 20.0;
const DIALOG_RADIUS: f32 = 8.0;

impl WindowTab {
    /// Whether the user named this tab, so its title outranks the shell's.
    ///
    /// A tab that follows its shell keeps `autoTitle`, and a tab nobody named
    /// has no saved title at all.
    pub(in crate::app::window) fn has_custom_title(&self) -> bool {
        self.custom_title
            && !self.saved.title.trim().is_empty()
            && self.saved.auto_title != Some(true)
    }
}

impl Prototype {
    /// Opens the rename dialog over the tab `tab`.
    ///
    /// Returns whether the dialog opened; a page tab has no title to rename.
    pub(in crate::app::window) fn open_tab_rename(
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
        let (icon, icon_original, icon_draft) = match self.rename_icon_picker(tab, cx) {
            Some((picker, style)) => (Some(picker), style.clone(), style),
            None => (None, None, None),
        };
        let restore_focus = window.focused(cx);
        self.ui.lifecycle.rename = Some(TabRenameDialog {
            tab,
            original: current,
            input: input.clone(),
            focus: cx.focus_handle(),
            restore_focus,
            icon,
            icon_original,
            icon_draft,
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
        true
    }

    /// The picker the dialog shows and the icon it starts from, while the tab
    /// has an icon to edit.
    ///
    /// Icons off, or a tab that is not a session, leaves the dialog with the
    /// name field alone, as `RenameDialog.tsx` hides the picker then.
    fn rename_icon_picker(
        &mut self,
        tab: usize,
        cx: &mut Context<Self>,
    ) -> Option<(Entity<TabIconPicker>, Option<TabIconStyle>)> {
        let saved = self.tabs.get(tab)?.saved.clone();
        let settings = self.factory.config.read(cx).config().tab_icons.clone();
        if !settings.enabled || !is_session_tab(&saved) {
            return None;
        }
        let inherited = inherited_tab_icon(&saved, &icon_config(&settings));
        let reset_key = if saved.tab_type == TabType::Ssh {
            keys::tab_appearance::TAB_ICONS_RESET_SSH_TAB
        } else {
            keys::tab_appearance::TAB_ICONS_RESET_TAB
        };
        let reset_label = self.rename_text(reset_key, cx);
        let owner = cx.entity().downgrade();
        let on_change: TabIconChangeHandler = Rc::new(move |style, app| {
            let _ = owner.update(app, |this, cx| this.remember_rename_icon(style, cx));
        });
        let props = TabIconPickerProps {
            id_prefix: SharedString::from(RENAME_ICON_PREFIX),
            value: saved.icon_style.clone(),
            inherited,
            reset_label: SharedString::from(reset_label),
            locale: self.ui.locale.clone(),
            theme: self.ui.theme,
            typography: ui_typography(self, cx),
            on_change,
        };
        let picker = cx.new(|cx| TabIconPicker::new(props, cx));
        Some((picker, saved.icon_style.clone()))
    }

    /// Records the icon the picker reports, until the dialog applies it.
    fn remember_rename_icon(&mut self, style: Option<TabIconStyle>, cx: &mut Context<Self>) {
        let Some(dialog) = self.ui.lifecycle.rename.as_mut() else {
            return;
        };
        if dialog.icon.is_none() || dialog.icon_draft == style {
            return;
        }
        dialog.icon_draft = style;
        cx.notify();
    }

    /// Gives the tab the icon the dialog holds, when the user changed it.
    ///
    /// The icon is its own edit, so it lands even when the name stays as it
    /// was; the choice reaches every open tab of the same saved connection.
    fn commit_rename_icon(&mut self, cx: &mut Context<Self>) {
        let Some((tab, original, draft)) = self.ui.lifecycle.rename.as_ref().and_then(|dialog| {
            dialog.icon.as_ref()?;
            Some((
                dialog.tab,
                dialog.icon_original.clone(),
                dialog.icon_draft.clone(),
            ))
        }) else {
            return;
        };
        if draft == original {
            return;
        }
        self.set_tab_icon_style(tab, draft, cx);
    }

    /// Sets the name the user typed and closes the dialog.
    ///
    /// A blank name, or one the tab already shows, leaves the name as it was.
    fn confirm_tab_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((tab, original, input)) = self
            .ui
            .lifecycle
            .rename
            .as_ref()
            .map(|dialog| (dialog.tab, dialog.original.clone(), dialog.input.clone()))
        else {
            return;
        };
        let name = input.read(cx).value().trim().to_string();
        self.commit_rename_icon(cx);
        self.close_tab_rename(window, cx);
        if name.is_empty() || name == original {
            return;
        }
        let Some(entry) = self.tabs.get_mut(tab) else {
            return;
        };
        entry.saved.set_title(name);
        // A name the user gave outranks the directory and command the shell
        // reports, so the tab stops following them.
        entry.saved.set_auto_title(Some(false));
        entry.saved.set_duplicate_base_title(None);
        entry.custom_title = true;
        self.refresh_local_titles(cx);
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
        // The icon is the dialog's other edit, so it lands here as well.
        self.commit_rename_icon(cx);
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
        // The tab follows its shell again, starting from the directory it is
        // already in, or from the shell's own name until one arrives.
        self.reset_local_tab_title(tab, cx);
        self.mark_workspace_dirty(cx);
        cx.notify();
    }

    /// Closes the dialog and returns the keyboard to the pane that had it.
    pub(in crate::app::window) fn close_tab_rename(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
    pub(in crate::app::window) fn tab_rename_modal_key(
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
                let picker = self
                    .ui
                    .lifecycle
                    .rename
                    .as_ref()
                    .and_then(|dialog| dialog.icon.clone());
                if let Some(picker) = picker
                    && picker.update(cx, |picker, cx| picker.dismiss_hex(window, cx))
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    return true;
                }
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
    pub(in crate::app::window) fn tab_rename_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let viewport = window.viewport_size();
        let theme = self.ui.theme;
        let colors = theme.colors;
        let (field, focus, tab, picker) = {
            let dialog = self.ui.lifecycle.rename.as_ref()?;
            (
                dialog.input.clone(),
                dialog.focus.clone(),
                dialog.tab,
                dialog.icon.clone(),
            )
        };
        let editing = picker.is_some();
        let title = self.rename_text(rename_title_key(editing), cx);
        let label = self.rename_text(keys::window::RENAME_NEW_NAME, cx);
        let close_label = self.rename_text(keys::window::CLOSE, cx);
        let footer = self.rename_dialog_footer(tab, &field, editing, theme, cx);
        let icon_area = picker.map(|picker| self.rename_icon_area(picker));
        let shared_hint = self.rename_icon_shared_hint(tab, cx);
        let close = button(
            RENAME_CLOSE_ID,
            "",
            Variant::Ghost,
            ButtonSize::IconSm,
            ButtonState::default(),
            theme,
        )
        .debug_selector(|| RENAME_CLOSE_ID.to_string())
        .role(Role::Button)
        .aria_label(close_label)
        .on_click(cx.listener(|this, _, window, cx| this.close_tab_rename(window, cx)))
        .action_icon(X, hsla(colors.muted_foreground, 1.0), 16.0);
        let card = div()
            .id(RENAME_DIALOG_ID)
            .debug_selector(|| RENAME_DIALOG_ID.to_string())
            .role(Role::Dialog)
            .aria_label(title.clone())
            .w(modal_width(viewport, rename_dialog_width(editing)))
            .max_h(modal_max_height(viewport, f32::from(viewport.height)))
            .p(px(DIALOG_PADDING))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .rounded(px(DIALOG_RADIUS))
            .border(px(1.0))
            .border_color(modal_border(theme, false))
            .bg(modal_surface(theme))
            .text_color(modal_foreground(theme))
            .shadow(modal_shadow(theme))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                // `RenameDialog.tsx` heads the dialog with a pencil and its
                // dialog content keeps a dismiss cross at the top right.
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon(PENCIL, hsla(colors.foreground, 1.0), 16.0))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(16.0))
                            .font_weight(gpui_kit::FontWeight(600.0))
                            .child(title),
                    )
                    .child(close),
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
            .children(icon_area)
            .children(shared_hint)
            .child(footer);
        let trapped = card.focus_trap(TRAP_ID, &focus);
        Some(
            div()
                .id("tab-rename-overlay")
                .debug_selector(|| "tab-rename-overlay".to_string())
                .absolute()
                .inset_0()
                .occlude()
                .bg(modal_scrim(theme))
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

    /// The buttons under the name field and the icon picker.
    fn rename_dialog_footer(
        &mut self,
        tab: usize,
        field: &Entity<InputState>,
        editing: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let cancel_label = self.rename_text(keys::window::RENAME_CANCEL, cx);
        let confirm_label = self.rename_text(
            if editing {
                keys::window::RENAME_SAVE
            } else {
                keys::window::RENAME_CONFIRM
            },
            cx,
        );
        let auto_label = self.rename_text(keys::window::RENAME_USE_AUTO_TITLE, cx);
        let show_auto = self.tabs.get(tab).is_some_and(|entry| {
            entry.saved.tab_type == TabType::Terminal && entry.has_custom_title()
        });
        let empty = field.read(cx).value().trim().is_empty();
        let cancel = button(
            RENAME_CANCEL_ID,
            cancel_label.clone(),
            Variant::Ghost,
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
        footer.child(div().flex_1()).child(cancel).child(confirm)
    }

    /// The picker, in a box that scrolls once it outgrows the dialog.
    fn rename_icon_area(&self, picker: Entity<TabIconPicker>) -> ScrollContainer {
        ScrollContainer::with_vertical_scrollbar(
            RENAME_ICON_AREA_ID,
            div()
                .id(RENAME_ICON_AREA_ID)
                .debug_selector(|| RENAME_ICON_AREA_ID.to_string())
                .flex_none()
                .w_full()
                .max_h(px(ICON_AREA_MAX_HEIGHT))
                .child(picker),
        )
    }

    /// The hint that a saved connection's tabs all show this icon.
    fn rename_icon_shared_hint(&self, tab: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shared = self.tabs.get(tab).is_some_and(|entry| {
            entry.saved.tab_type == TabType::Ssh && saved_profile_id(&entry.saved).is_some()
        });
        if !shared {
            return None;
        }
        let colors = self.ui.theme.colors;
        let hint = self.rename_text(keys::tab_appearance::TAB_ICONS_CONNECTION_SHARED, cx);
        Some(
            div()
                .id(RENAME_ICON_SHARED_ID)
                .debug_selector(|| RENAME_ICON_SHARED_ID.to_string())
                .text_size(px(11.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(hint)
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

/// The heading the dialog carries: editing a tab with an icon is more than a
/// rename.
fn rename_title_key(editing: bool) -> TranslationKey {
    if editing {
        keys::window::RENAME_EDIT_TITLE
    } else {
        keys::window::RENAME_TITLE
    }
}

/// The width the dialog takes, wider while the icon picker shows.
fn rename_dialog_width(editing: bool) -> f32 {
    if editing {
        DIALOG_WIDTH_WITH_ICONS
    } else {
        DIALOG_WIDTH
    }
}

/// The saved profile a tab was opened from, when it names one.
fn saved_profile_id(tab: &Tab) -> Option<&str> {
    let id = tab.connection.as_ref()?.profile_id.as_deref()?;
    (!id.trim().is_empty()).then_some(id)
}

/// The interface scale the window draws its surfaces at.
fn ui_typography(prototype: &Prototype, cx: &App) -> UiTypography {
    UiTypography::for_scale(prototype.factory.config.read(cx).config().ui_scale_percent)
}

/// The icon settings in the shape the resolver reads.
///
/// The cards translate the same settings the same way in `tab_visuals`; the
/// conversion lives here too because that module keeps it private.
fn icon_config(config: &SavedTabIconConfig) -> TabIconConfig {
    TabIconConfig {
        enabled: config.enabled,
        agents: config.agents,
        shells: config
            .shells
            .iter()
            .map(|(key, style)| {
                (
                    key.clone(),
                    TabIconStyle {
                        icon: style.icon.clone(),
                        color: style.color.clone(),
                    },
                )
            })
            .collect(),
    }
}
