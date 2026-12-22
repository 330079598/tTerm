//! The connection editor's tab-icon field, from `ConnectionIconField.tsx`.
//!
//! The field shows the icon the connection's tabs carry and the button that
//! opens the picker, so the form keeps its height until the user asks for the
//! tall picker. The picker edits the whole choice, icon and color, and reports
//! it back into the draft; nothing reaches the saved profile until the form is
//! saved.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, Entity, Role, SharedString, WeakEntity, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::workspace::tab_icons::{
    ResolvedTabIcon, TabIconStyle, apply_tab_icon_style, ssh_tab_icon,
};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::tab_icons::{TabIconGlyphProps, tab_icon_glyph};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::super::super::SavedConnectionsUi;
use super::super::Editor;
use super::super::state::picker_style;
use super::super::view::{field_hint, section_label};
use super::{
    EDITOR_TAB_ICON_DESC_ID, EDITOR_TAB_ICON_ID, EDITOR_TAB_ICON_PICKER_ID,
    EDITOR_TAB_ICON_TOGGLE_ID, TAB_ICON_PREFIX, TAB_ICON_PREVIEW, session_controls_disabled,
};
use crate::locale::Locale;
use crate::tab_icon_picker::{TabIconChangeHandler, TabIconPicker, TabIconPickerProps};

impl SavedConnectionsUi {
    /// The icon this connection's tabs show, picked behind a button since the
    /// picker is tall, as `ConnectionIconField.tsx` shows it.
    pub(super) fn session_tab_icon_field(&self, cx: &mut Context<Self>, editor: &Editor) -> Div {
        if !self.tab_icons_enabled(cx) {
            return div();
        }
        let theme = self.theme;
        let colors = theme.colors;
        let open = editor.session.tab_icon_open;
        let disabled = session_controls_disabled(editor);
        let label = self.text(cx, keys::CONNECTION_TAB_ICON);
        let description = self.text(cx, keys::tab_appearance::TAB_ICONS_CONNECTION_SHARED);
        let toggle_label = self.text(
            cx,
            if open {
                keys::tab_appearance::TAB_ICONS_DONE
            } else {
                keys::tab_appearance::TAB_ICONS_CHANGE
            },
        );
        let chosen = editor.session.tab_icon.as_ref().map(picker_style);
        let shown = apply_tab_icon_style(&inherited_ssh_icon(), chosen.as_ref());
        let glyph = tab_icon_glyph(TabIconGlyphProps {
            icon: &shown.icon,
            color: &shown.color,
            fallback_color: hsla(colors.foreground, 1.0),
            size: TAB_ICON_PREVIEW,
            local_badge: false,
            badge_fg: hsla(colors.background, 1.0),
            badge_bg: hsla(colors.foreground, 1.0),
        });
        let toggle = button(
            EDITOR_TAB_ICON_TOGGLE_ID,
            toggle_label.clone(),
            Variant::Outline,
            ButtonSize::Xs,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(|| EDITOR_TAB_ICON_TOGGLE_ID.to_string())
        .role(Role::Button)
        .aria_label(toggle_label)
        .aria_expanded(open)
        .when(!disabled, |toggle| {
            toggle
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.toggle_editor_tab_icon(cx)))
        });
        let row = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(glyph)
            .child(div().flex_1())
            .child(toggle);
        let picker = self.open_editor_tab_icon_picker(cx, editor).map(|picker| {
            div()
                .id(EDITOR_TAB_ICON_PICKER_ID)
                .debug_selector(|| EDITOR_TAB_ICON_PICKER_ID.to_string())
                .mt(px(6.0))
                .child(picker)
                .into_any_element()
        });
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(section_label(theme, label))
            .child(
                div()
                    .id(EDITOR_TAB_ICON_ID)
                    .debug_selector(|| EDITOR_TAB_ICON_ID.to_string())
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(row)
                    .child(field_hint(EDITOR_TAB_ICON_DESC_ID, description, theme))
                    .children(picker),
            )
    }

    /// The picker, while the row is expanded and one was already built.
    ///
    /// The palette and the scale are written back here, so a theme the user
    /// picks while the row is open reaches the swatches the picker drew with
    /// the old one.
    fn open_editor_tab_icon_picker(
        &self,
        cx: &mut Context<Self>,
        editor: &Editor,
    ) -> Option<Entity<TabIconPicker>> {
        if !editor.session.tab_icon_open {
            return None;
        }
        let picker = editor.session.tab_icon_picker.clone()?;
        let theme = self.theme;
        let typography = self.editor_typography(cx);
        picker.update(cx, |picker, cx| {
            picker.set_inherited(inherited_ssh_icon(), cx);
            picker.set_theme(theme, typography, cx);
        });
        Some(picker)
    }

    /// Shows or hides the icon picker, building it the first time.
    pub(super) fn toggle_editor_tab_icon(&mut self, cx: &mut Context<Self>) {
        let theme = self.theme;
        let locale = self.locale.clone();
        let typography = self.editor_typography(cx);
        let reset_label = self.text(cx, keys::tab_appearance::TAB_ICONS_RESET_SSH_TAB);
        let owner = cx.entity().downgrade();
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if session_controls_disabled(editor) {
            return;
        }
        editor.session.tab_icon_open = !editor.session.tab_icon_open;
        if editor.session.tab_icon_open && editor.session.tab_icon_picker.is_none() {
            let value = editor.session.tab_icon.as_ref().map(picker_style);
            editor.session.tab_icon_picker = Some(new_tab_icon_picker(
                TabIconPickerSetup {
                    value,
                    reset_label,
                    theme,
                    locale,
                    typography,
                    owner,
                },
                cx,
            ));
        }
        cx.notify();
    }

    /// Stores the icon and color the picker reported; `None` keeps the host's
    /// own icon.
    pub(super) fn set_editor_tab_icon_style(
        &mut self,
        style: Option<TabIconStyle>,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if session_controls_disabled(editor) {
            return;
        }
        editor.session.set_tab_icon_style(style.as_ref());
        cx.notify();
    }

    /// The interface scale the picker draws its section labels at.
    fn editor_typography(&self, cx: &App) -> UiTypography {
        let scale = self
            .workspace
            .upgrade()
            .map(|workspace| {
                workspace
                    .read(cx)
                    .factory
                    .config
                    .read(cx)
                    .config()
                    .ui_scale_percent
            })
            .unwrap_or_default();
        UiTypography::for_scale(scale)
    }

    /// Whether the app's settings show a tab icon at all.
    fn tab_icons_enabled(&self, cx: &App) -> bool {
        self.workspace.upgrade().is_none_or(|workspace| {
            workspace
                .read(cx)
                .factory
                .config
                .read(cx)
                .config()
                .tab_icons
                .enabled
        })
    }
}

impl Editor {
    /// Closes an open hex field on this editor's tab-icon picker, returning
    /// whether one was open.
    pub(crate) fn dismiss_tab_icon_hex(&self, window: &mut Window, cx: &mut App) -> bool {
        self.session
            .tab_icon_picker
            .as_ref()
            .is_some_and(|picker| picker.update(cx, |picker, cx| picker.dismiss_hex(window, cx)))
    }
}

/// The icon a host shows before it reports the distribution it runs.
///
/// The editor's draft carries no distribution — the host reports it once a
/// connection is up — so a connection without a chosen icon shows the server,
/// as `sshTabIcon(form.distro)` does before its first connection.
fn inherited_ssh_icon() -> ResolvedTabIcon {
    ssh_tab_icon(None)
}

/// What the icon picker is built from, passed in one piece.
struct TabIconPickerSetup {
    value: Option<TabIconStyle>,
    reset_label: String,
    theme: Theme,
    locale: Entity<Locale>,
    typography: UiTypography,
    owner: WeakEntity<SavedConnectionsUi>,
}

/// Builds the picker that edits this connection's icon.
fn new_tab_icon_picker(
    setup: TabIconPickerSetup,
    cx: &mut Context<SavedConnectionsUi>,
) -> Entity<TabIconPicker> {
    let TabIconPickerSetup {
        value,
        reset_label,
        theme,
        locale,
        typography,
        owner,
    } = setup;
    let on_change: TabIconChangeHandler = Rc::new(move |style, app| {
        let _ = owner.update(app, |this, cx| this.set_editor_tab_icon_style(style, cx));
    });
    let props = TabIconPickerProps {
        id_prefix: SharedString::from(TAB_ICON_PREFIX),
        value,
        inherited: inherited_ssh_icon(),
        reset_label: SharedString::from(reset_label),
        locale,
        theme,
        typography,
        on_change,
    };
    cx.new(|cx| TabIconPicker::new(props, cx))
}
