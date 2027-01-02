//! Shared choices for device defaults and per-server recording overrides.
use gpui_kit::component::Disableable as _;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, div, px};
use tterm_core::i18n::keys::server_monitor as k;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::monitor::archive::recording::Mode;
use tterm_ui::components::icons::{CHEVRON_DOWN, icon};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

pub(crate) const MODES: [Mode; 3] = [Mode::Live, Mode::Foreground, Mode::Continuous];

pub(crate) fn mode_key(mode: Mode) -> TranslationKey {
    match mode {
        Mode::Live => k::MODE_LIVE,
        Mode::Foreground => k::MODE_FOREGROUND,
        Mode::Continuous => k::MODE_CONTINUOUS,
    }
}

pub(crate) fn picker<T: 'static, V: Copy + PartialEq + 'static>(
    id: &'static str,
    selected: V,
    options: Vec<(V, String)>,
    disabled: bool,
    theme: Theme,
    cx: &mut Context<T>,
    select: impl Fn(&mut T, V, &mut Context<T>) + Copy + 'static,
) -> Div {
    let label = options
        .iter()
        .find(|(value, _)| *value == selected)
        .map(|(_, s)| s.clone())
        .unwrap_or_default();
    let owner = cx.weak_entity();
    let trigger = Button::new(id)
        .ghost()
        .disabled(disabled)
        .accessibility_label(label.clone())
        .h(px(28.))
        .px(px(9.))
        .rounded(px(5.))
        .bg(hsla(theme.colors.muted, 0.72))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(12.))
                .line_height(px(16.))
                .child(label)
                .child(icon(
                    CHEVRON_DOWN,
                    hsla(theme.colors.muted_foreground, 1.),
                    13.,
                )),
        );
    let menu = trigger.dropdown_menu(move |mut menu, _, _| {
        for (index, (value, label)) in options.iter().cloned().enumerate() {
            let owner = owner.clone();
            let text = label.clone();
            menu = menu.item(
                PopupMenuItem::element(move |_, _| {
                    div()
                        .debug_selector(move || format!("{id}-{index}"))
                        .child(text.clone())
                })
                .accessibility_label(label)
                .checked(value == selected)
                .on_click(move |_, _, app| {
                    if !disabled && value != selected {
                        let _ = owner.update(app, |view, cx| select(view, value, cx));
                    }
                }),
            );
        }
        menu
    });
    div()
        .flex_none()
        .debug_selector(move || id.to_owned())
        .child(menu)
}
