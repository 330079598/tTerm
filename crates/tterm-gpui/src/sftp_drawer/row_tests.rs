//! The row's visual states: which accent the left bar takes.

use tterm_ui::tokens::palette::DARK;

use crate::sftp_drawer::row::highlight_bar_color;

#[test]
fn a_selected_row_takes_the_primary_accent_even_when_it_is_active() {
    let colors = DARK.colors;
    assert_eq!(
        highlight_bar_color(true, true, DARK),
        Some(colors.primary),
        "the selected rule comes after the active rule, as it does in the stylesheet"
    );
    assert_eq!(highlight_bar_color(false, true, DARK), Some(colors.primary));
    assert_eq!(
        highlight_bar_color(true, false, DARK),
        Some(colors.accent),
        "a focused but unselected row keeps the accent bar"
    );
    assert_eq!(
        highlight_bar_color(false, false, DARK),
        None,
        "an ordinary row has no accent bar"
    );
}
