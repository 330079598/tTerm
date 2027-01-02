//! Both interval selectors offer the same presets. Only settings writes a default.

use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, div};

/// Keep a manually entered interval available alongside the standard choices.
pub(crate) fn interval_menu<T: 'static>(
    id: &'static str,
    trigger: Button,
    seconds: u64,
    cx: &mut Context<T>,
    select: fn(&mut T, u64, &mut Context<T>),
) -> Div {
    let owner = cx.weak_entity();
    let picker = trigger.dropdown_menu(move |mut menu, _, _| {
        let mut choices = vec![1, 2, 5, 10, 15, 30, 60];
        if let Err(index) = choices.binary_search(&seconds) {
            choices.insert(index, seconds);
        }
        for choice in choices {
            let owner = owner.clone();
            let item = PopupMenuItem::element(move |_, _| {
                div()
                    .debug_selector(move || format!("{id}-{choice}"))
                    .child(format!("{choice} s"))
            })
            .accessibility_label(format!("{choice} s"))
            .checked(seconds == choice)
            .on_click(move |_, _, app| {
                let _ = owner.update(app, |view, cx| select(view, choice, cx));
            });
            menu = menu.item(item);
        }
        menu
    });
    div()
        .debug_selector(move || id.to_owned())
        .flex_none()
        .child(picker)
}
