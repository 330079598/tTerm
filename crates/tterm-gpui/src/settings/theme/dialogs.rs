//! The duplicate-name prompt, the delete confirmation and the theme editor
//! above the page.
//!
//! Copying a theme asks for a name first, and deleting a custom theme asks for
//! confirmation, because both write the shared theme store. A dialog whose
//! write is still running stays open until the store reports back. The theme
//! editor is the page's own modal (see [`super::editor`]), so this module only
//! hands the overlay slot to it while it is open.

use gpui_kit::base::FocusTrapElement;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, Entity, FocusHandle, FontWeight, KeyDownEvent,
    MouseButton, Role, Stateful, Subscription, Window, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::theme::catalog::{THEME_CATALOG_SOURCE, load_theme_catalog};
use tterm_core::theme::types::{CustomTheme, PRESET_THEME_IDS};
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{TRIANGLE_ALERT, X, icon};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::surface::{
    modal_border, modal_close_hover, modal_destructive_badge_bg, modal_foreground, modal_scrim,
    modal_shadow, modal_surface, modal_viewport_frame,
};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::editor::ThemeEditorMode;
use super::{ThemeSetting, ThemeSettingEvent};

/// The prompt and its controls.
pub(crate) const DUPLICATE_DIALOG_ID: &str = "settings-theme-duplicate-dialog";
pub(crate) const DUPLICATE_TRAP_ID: &str = "settings-theme-duplicate-trap";
pub(crate) const DUPLICATE_NAME_ID: &str = "settings-theme-duplicate-name";
pub(crate) const DUPLICATE_ERROR_ID: &str = "settings-theme-duplicate-error";
pub(crate) const DUPLICATE_CANCEL_ID: &str = "settings-theme-duplicate-cancel";
pub(crate) const DUPLICATE_CONFIRM_ID: &str = "settings-theme-duplicate-confirm";
/// The delete confirmation and its controls.
pub(crate) const DELETE_DIALOG_ID: &str = "settings-theme-delete-dialog";
pub(crate) const DELETE_TRAP_ID: &str = "settings-theme-delete-trap";
pub(crate) const DELETE_ERROR_ID: &str = "settings-theme-delete-error";
pub(crate) const DELETE_CANCEL_ID: &str = "settings-theme-delete-cancel";
pub(crate) const DELETE_CONFIRM_ID: &str = "settings-theme-delete-confirm";

/// The dialog width Tauri's `sm:max-w-md` resolves to.
const CARD_WIDTH: f32 = 448.0;
/// Taller dialogs scroll their body instead of growing past the window.
const CARD_MAX_HEIGHT: f32 = 560.0;

/// The dialog above the page, only one at a time.
pub(super) enum ThemeDialog {
    Duplicate(DuplicateTheme),
    Delete(DeleteTheme),
}

impl ThemeDialog {
    #[cfg(test)]
    pub(super) fn error(&self) -> Option<&str> {
        match self {
            Self::Duplicate(draft) => draft.error.as_deref(),
            Self::Delete(draft) => draft.error.as_deref(),
        }
    }

    fn submitting(&self) -> bool {
        match self {
            Self::Duplicate(draft) => draft.submitting,
            Self::Delete(draft) => draft.submitting,
        }
    }
}

/// The name prompt for a copy.
pub(super) struct DuplicateTheme {
    pub(super) source_id: String,
    pub(super) name_input: Entity<InputState>,
    pub(super) name: String,
    pub(super) error: Option<String>,
    /// Whether the copy is applied and handed to the editor, as a library
    /// theme's Copy and edit action does.
    pub(super) copy_and_edit: bool,
    pub(super) submitting: bool,
    _events: Option<Subscription>,
}

/// The destructive confirmation for a custom theme.
pub(super) struct DeleteTheme {
    pub(super) theme_id: String,
    pub(super) error: Option<String>,
    pub(super) submitting: bool,
}

/// One dialog's header, body and footer.
struct ModalParts<'a> {
    id: &'static str,
    trap_id: &'static str,
    title: String,
    description: String,
    body: Option<AnyElement>,
    footer: Div,
    focus: &'a FocusHandle,
    destructive: bool,
    close_label: String,
}

impl ThemeSetting {
    /// Renders the editor or the open dialog, if any, above the page.
    pub(crate) fn dialog(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if let Some(editor) = self.editor_element() {
            return Some(editor);
        }
        let theme = self.theme;
        let focus = self.focus.clone();
        let draft = self.dialog.as_ref()?;
        Some(match draft {
            ThemeDialog::Duplicate(draft) => self.duplicate_dialog(draft, theme, &focus, cx),
            ThemeDialog::Delete(draft) => self.delete_dialog(draft, theme, &focus, cx),
        })
    }

    /// Whether a dialog's write is still running.
    pub(super) fn dialog_busy(&self) -> bool {
        self.dialog.as_ref().is_some_and(ThemeDialog::submitting)
    }

    /// Closes the editor, the importer or the dialog for Escape. Returns
    /// whether the page had something above it.
    pub(crate) fn dismiss_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(editor) = self.editor.clone() {
            editor.update(cx, |editor, cx| editor.cancel_for_escape(window, cx));
            return true;
        }
        if let Some(import) = self.import.clone() {
            import.update(cx, |import, cx| import.cancel_for_escape(window, cx));
            return true;
        }
        if self.dialog.is_none() {
            return false;
        }
        if self.dialog_busy() {
            return true;
        }
        self.dialog = None;
        self.focus.focus(window, cx);
        cx.notify();
        true
    }

    /// Opens the name prompt for a copy of `theme_id`.
    pub(super) fn open_duplicate_dialog(
        &mut self,
        theme_id: String,
        copy_and_edit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saving || self.dialog_busy() {
            return;
        }
        let default_name = self.duplicate_default_name(cx, &theme_id, copy_and_edit);
        let name_input = cx.new(|cx| InputState::new(window, cx));
        name_input.update(cx, |state, cx| {
            state.set_value(default_name.clone(), window, cx);
            state.focus(window, cx);
        });
        let events = cx.subscribe_in(&name_input, window, |this, field, event, _window, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            if let Some(ThemeDialog::Duplicate(draft)) = &mut this.dialog {
                draft.name = field.read(cx).value().to_string();
                draft.error = None;
                cx.notify();
            }
        });
        self.dialog = Some(ThemeDialog::Duplicate(DuplicateTheme {
            source_id: theme_id,
            name_input,
            name: default_name,
            error: None,
            copy_and_edit,
            submitting: false,
            _events: Some(events),
        }));
        cx.notify();
    }

    /// The name a copy starts with: a library theme keeps its name, while a
    /// preset or custom theme gets a " Copy" suffix.
    fn duplicate_default_name(&self, cx: &App, theme_id: &str, copy_and_edit: bool) -> String {
        if let Ok(catalog) = load_theme_catalog()
            && let Some(theme) = catalog.iter().find(|theme| theme.id == theme_id)
        {
            return theme.name.clone();
        }
        if copy_and_edit {
            return theme_id.to_string();
        }
        if PRESET_THEME_IDS.contains(&theme_id) {
            return format!("{} Copy", self.preset_name(cx, theme_id));
        }
        self.config
            .read(cx)
            .standalone_custom_themes()
            .iter()
            .find(|theme| theme.id == theme_id)
            .map_or_else(
                || "Theme Copy".to_string(),
                |theme| format!("{} Copy", theme.name),
            )
    }

    /// Opens the destructive confirmation for a custom theme.
    pub(super) fn open_delete_dialog(&mut self, theme_id: String, cx: &mut Context<Self>) {
        if self.saving || self.dialog_busy() {
            return;
        }
        self.dialog = Some(ThemeDialog::Delete(DeleteTheme {
            theme_id,
            error: None,
            submitting: false,
        }));
        cx.notify();
    }

    /// Runs the open dialog's primary action.
    pub(super) fn confirm_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog_busy() {
            return;
        }
        match self.dialog.as_ref() {
            Some(ThemeDialog::Duplicate(_)) => self.confirm_duplicate(window, cx),
            Some(ThemeDialog::Delete(_)) => self.confirm_delete(cx),
            None => {}
        }
    }

    fn confirm_duplicate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let required = self.text(cx, keys::proxies::ERROR_NAME);
        let Some(ThemeDialog::Duplicate(draft)) = &mut self.dialog else {
            return;
        };
        if draft.submitting {
            return;
        }
        let name = draft.name.trim().to_string();
        if name.is_empty() {
            draft.error = Some(required);
            // The prompt keeps the keyboard, so the user can fix the name.
            draft
                .name_input
                .update(cx, |state, cx| state.focus(window, cx));
            cx.notify();
            return;
        }
        draft.submitting = true;
        draft.error = None;
        let source_id = draft.source_id.clone();
        let copy_and_edit = draft.copy_and_edit;
        let config = self.config.clone();
        let task = config.update(cx, |config, cx| config.duplicate_theme(source_id, name, cx));
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    this.finish_duplicate(result, copy_and_edit, window, cx)
                });
            });
        })
        .detach();
        cx.notify();
    }

    fn finish_duplicate(
        &mut self,
        result: Result<CustomTheme, String>,
        copy_and_edit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(copy) => {
                self.dialog = None;
                if copy_and_edit {
                    if self.library.open {
                        self.library.close();
                    }
                    self.select_theme_by_id(copy.id.clone(), cx);
                    self.request_editor_for(copy.id, window, cx);
                }
                cx.notify();
            }
            Err(error) => {
                if let Some(ThemeDialog::Duplicate(draft)) = &mut self.dialog {
                    draft.submitting = false;
                    draft.error = Some(error);
                }
                self.error_toast(
                    cx,
                    keys::theme_editor::THEME_EDITOR_DUPLICATE_FAILED,
                    String::new(),
                );
                cx.notify();
            }
        }
    }

    fn confirm_delete(&mut self, cx: &mut Context<Self>) {
        let Some(ThemeDialog::Delete(draft)) = &mut self.dialog else {
            return;
        };
        if draft.submitting {
            return;
        }
        draft.submitting = true;
        draft.error = None;
        let theme_id = draft.theme_id.clone();
        let config = self.config.clone();
        let task = config.update(cx, |config, cx| config.delete_custom_theme(theme_id, cx));
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| this.finish_delete(result, cx));
        })
        .detach();
        cx.notify();
    }

    fn finish_delete(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        match result {
            Ok(()) => {
                self.dialog = None;
                self.reload(cx);
                self.sync_library_favorites(cx);
                self.sync_slot_selects(cx);
                cx.notify();
            }
            Err(error) => {
                if let Some(ThemeDialog::Delete(draft)) = &mut self.dialog {
                    draft.submitting = false;
                    draft.error = Some(error);
                }
                self.error_toast(
                    cx,
                    keys::theme_editor::THEME_EDITOR_DELETE_FAILED,
                    String::new(),
                );
                cx.notify();
            }
        }
    }

    /// Opens the editor on a saved theme.
    pub(super) fn request_editor_for(
        &mut self,
        theme_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_editor(ThemeEditorMode::Edit { theme_id }, window, cx);
        cx.notify();
    }

    /// Opens the editor on a new theme based on the default.
    pub(super) fn request_new_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_editor(
            ThemeEditorMode::Create {
                base_theme_id: None,
            },
            window,
            cx,
        );
        cx.notify();
    }

    /// Asks the window to open the library's attribution link.
    pub(super) fn open_catalog_source(&mut self, cx: &mut Context<Self>) {
        cx.emit(ThemeSettingEvent::OpenUrl(THEME_CATALOG_SOURCE.to_string()));
        cx.notify();
    }

    /// Escape cancels the dialog, Enter runs its primary action.
    fn dialog_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog_busy() {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" => {
                window.prevent_default();
                cx.stop_propagation();
                self.dismiss_dialog(window, cx);
            }
            "enter" => {
                window.prevent_default();
                cx.stop_propagation();
                self.confirm_dialog(window, cx);
            }
            _ => {}
        }
    }

    fn duplicate_dialog(
        &self,
        draft: &DuplicateTheme,
        theme: Theme,
        focus: &FocusHandle,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = theme.with_card_alpha(1.0);
        let title = self.text(cx, keys::theme_editor::THEME_EDITOR_DUPLICATE);
        let description = self.text(cx, keys::theme_editor::THEME_EDITOR_DUPLICATE_NAME);
        let close_label = self.text(cx, keys::COMMON_CLOSE);
        let label = self.text(cx, keys::theme_editor::THEME_EDITOR_NAME);
        let mut body = div().flex().flex_col().gap(px(10.0)).child(
            div()
                .flex()
                .flex_col()
                .child(muted_label(theme, label))
                .child(field_input(theme, draft)),
        );
        if let Some(error) = &draft.error {
            body = body.child(alert(theme, DUPLICATE_ERROR_ID, error));
        }
        let footer = duplicate_footer(self, cx, theme, draft);
        modal(
            theme,
            ModalParts {
                id: DUPLICATE_DIALOG_ID,
                trap_id: DUPLICATE_TRAP_ID,
                title,
                description,
                body: Some(body.into_any_element()),
                footer,
                focus,
                destructive: false,
                close_label,
            },
            cx,
            ThemeSetting::dialog_key,
        )
    }

    fn delete_dialog(
        &self,
        draft: &DeleteTheme,
        theme: Theme,
        focus: &FocusHandle,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = theme.with_card_alpha(1.0);
        let title = self.text(cx, keys::theme_editor::THEME_EDITOR_DELETE);
        let description = self.text(cx, keys::theme_editor::THEME_EDITOR_CONFIRM_DELETE);
        let close_label = self.text(cx, keys::COMMON_CLOSE);
        let body = draft.error.as_ref().map(|error| {
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(alert(theme, DELETE_ERROR_ID, error))
                .into_any_element()
        });
        let footer = delete_footer(self, cx, theme, draft);
        modal(
            theme,
            ModalParts {
                id: DELETE_DIALOG_ID,
                trap_id: DELETE_TRAP_ID,
                title,
                description,
                body,
                footer,
                focus,
                destructive: true,
                close_label,
            },
            cx,
            ThemeSetting::dialog_key,
        )
    }
}

fn field_input(theme: Theme, draft: &DuplicateTheme) -> Stateful<Div> {
    div()
        .id(DUPLICATE_NAME_ID)
        .debug_selector(|| DUPLICATE_NAME_ID.to_string())
        .w_full()
        .child(input(
            &draft.name_input,
            InputOptions {
                theme: Some(theme),
                disabled: draft.submitting,
                ..InputOptions::default()
            },
        ))
}

fn duplicate_footer(
    page: &ThemeSetting,
    cx: &mut Context<ThemeSetting>,
    theme: Theme,
    draft: &DuplicateTheme,
) -> Div {
    let cancel = page.text(cx, keys::COMMON_CANCEL);
    let confirm = page.text(cx, keys::theme_editor::THEME_EDITOR_DUPLICATE);
    let cancel_button = dialog_button(theme, DUPLICATE_CANCEL_ID, cancel, Variant::Outline, false);
    let confirm_button = dialog_button(
        theme,
        DUPLICATE_CONFIRM_ID,
        confirm,
        Variant::Default,
        draft.submitting,
    );
    footer(cx, cancel_button, confirm_button, draft.submitting)
}

fn delete_footer(
    page: &ThemeSetting,
    cx: &mut Context<ThemeSetting>,
    theme: Theme,
    draft: &DeleteTheme,
) -> Div {
    let cancel = page.text(cx, keys::COMMON_CANCEL);
    let confirm = page.text(cx, keys::COMMON_DELETE);
    let cancel_button = dialog_button(theme, DELETE_CANCEL_ID, cancel, Variant::Outline, false);
    let confirm_button = dialog_button(
        theme,
        DELETE_CONFIRM_ID,
        confirm,
        Variant::Destructive,
        draft.submitting,
    );
    footer(cx, cancel_button, confirm_button, draft.submitting)
}

/// The two dialog buttons, wired only while the write is not running.
fn footer(
    cx: &mut Context<ThemeSetting>,
    cancel_button: Stateful<Div>,
    confirm_button: Stateful<Div>,
    submitting: bool,
) -> Div {
    let mut footer = div().flex().gap(px(8.0));
    if submitting {
        return footer.child(cancel_button).child(confirm_button);
    }
    footer = footer
        .child(cancel_button.on_click(cx.listener(|this, _, window, cx| {
            this.dismiss_dialog(window, cx);
        })))
        .child(
            confirm_button
                .on_click(cx.listener(|this, _, window, cx| this.confirm_dialog(window, cx))),
        );
    footer
}

fn dialog_button(
    theme: Theme,
    id: &'static str,
    label: String,
    variant: Variant,
    disabled: bool,
) -> Stateful<Div> {
    button(
        id,
        label.clone(),
        variant,
        ButtonSize::Default,
        ButtonState {
            disabled,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(move || id.to_string())
    .role(Role::Button)
    .aria_label(label)
}

fn muted_label(theme: Theme, text: String) -> Div {
    div()
        .mb(px(5.0))
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(hsla(theme.colors.muted_foreground, 1.0))
        .child(text)
}

fn alert(theme: Theme, id: &'static str, text: &str) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .p(px(10.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(theme.colors.destructive, 0.4))
        .bg(hsla(theme.colors.destructive, 0.1))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(hsla(theme.colors.destructive, 1.0))
        .child(text.to_string())
}

/// Draws the scrim and a centred card, trapping focus and keyboard shortcuts.
fn modal(
    theme: Theme,
    parts: ModalParts<'_>,
    cx: &mut Context<ThemeSetting>,
    on_key: fn(&mut ThemeSetting, &KeyDownEvent, &mut Window, &mut Context<ThemeSetting>),
) -> AnyElement {
    let ModalParts {
        id,
        trap_id,
        title,
        description,
        body,
        footer,
        focus,
        destructive,
        close_label,
    } = parts;
    let header = dialog_header(theme, title, description, destructive);
    let close_id = format!("{id}-close");
    let close = close_button(
        theme,
        close_id,
        close_label,
        cx.listener(|this, _, window, cx| {
            this.dismiss_dialog(window, cx);
        }),
    );
    let mut card = div()
        .id(id)
        .debug_selector(move || id.to_string())
        .relative()
        .w(px(CARD_WIDTH))
        .max_w_full()
        .max_h(px(CARD_MAX_HEIGHT))
        .min_w_0()
        .min_h_0()
        .flex()
        .flex_col()
        .rounded(px(8.0))
        .border(px(1.0))
        .border_color(modal_border(theme, destructive))
        .bg(modal_surface(theme))
        .text_color(modal_foreground(theme))
        .shadow(modal_shadow(theme))
        .p(px(24.0))
        .gap(px(16.0))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(header);
    if let Some(body) = body {
        card = card.child(ScrollContainer::with_vertical_scrollbar(
            "settings-theme-dialog-body-scroll",
            div()
                .id("settings-theme-dialog-body")
                .flex()
                .min_h(px(0.0))
                .flex_col()
                .gap(px(14.0))
                .child(body),
        ));
    }
    let card = card
        .child(div().flex().justify_end().gap(px(8.0)).child(footer))
        .child(close);
    let trapped = card.focus_trap(trap_id, focus);
    div()
        .absolute()
        .inset_0()
        .occlude()
        .bg(modal_scrim(theme))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                this.dismiss_dialog(window, cx);
            }),
        )
        .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            on_key(this, event, window, cx)
        }))
        .child(modal_viewport_frame(trapped))
        .into_any_element()
}

fn dialog_header(theme: Theme, title: String, description: String, destructive: bool) -> Div {
    let colors = theme.colors;
    let mut title_row = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .text_size(px(18.0))
        .line_height(px(22.0))
        .font_weight(FontWeight(600.0));
    if destructive {
        title_row = title_row.child(
            div()
                .size(px(24.0))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .bg(modal_destructive_badge_bg(theme))
                .child(icon(TRIANGLE_ALERT, hsla(colors.destructive, 1.0), 14.0)),
        );
    }
    let mut header = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(title_row.child(title));
    if !description.is_empty() {
        header = header.child(description_block(theme, description));
    }
    header
}

fn description_block(theme: Theme, description: String) -> Div {
    let mut block = div()
        .flex()
        .flex_col()
        .w_full()
        .text_size(px(14.0))
        .line_height(px(20.0))
        .text_color(hsla(theme.colors.muted_foreground, 1.0));
    for line in description.split('\n') {
        block = block.child(
            div()
                .min_h(px(20.0))
                .whitespace_normal()
                .child(line.to_owned()),
        );
    }
    block
}

fn close_button(
    theme: Theme,
    id: String,
    label: String,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let colors = theme.colors;
    let selector = id.clone();
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .absolute()
        .top(px(16.0))
        .right(px(16.0))
        .p(px(4.0))
        .rounded(px(4.0))
        .opacity(0.7)
        .cursor_pointer()
        .role(Role::Button)
        .aria_label(label.clone())
        .hover(move |style| style.opacity(1.0).bg(modal_close_hover(theme)))
        .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
        .on_click(on_click)
        .action_icon(X, hsla(colors.foreground, 1.0), 16.0)
}
