//! The library browser's detail panel for the highlighted theme.

use gpui_kit::{Div, FontWeight, MouseButton, Role, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::STAR;
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::tokens::color::Hsl;
use tterm_ui::tokens::gpui::hsla;

use super::library::LIBRARY_DETAIL_ID;
use super::palette_preview::{terminal_palette_preview, theme_preview_swatches};
use super::*;

/// The star in the detail header and the sample preview under it.
pub(crate) const LIBRARY_DETAIL_STAR_ID: &str = "settings-theme-library-detail-star";
pub(crate) const LIBRARY_PREVIEW_ID: &str = "settings-theme-library-preview";
/// Lucide's yellow-500, the fill a starred theme uses.
const STAR_COLOR: Hsl = Hsl::new(48.0, 96.0, 53.0);

impl ThemeSetting {
    /// The highlighted theme's name, swatches and terminal sample.
    pub(crate) fn library_detail(&mut self, cx: &mut Context<Self>) -> ScrollContainer {
        let colors = self.theme.colors;
        let selected = self.library.selected_theme().cloned();
        let current = self.effective_theme(cx).id;
        let detail = div()
            .id(LIBRARY_DETAIL_ID)
            .debug_selector(|| LIBRARY_DETAIL_ID.to_string())
            .min_w(px(0.0))
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .p(px(12.0));
        let Some(theme) = selected else {
            return ScrollContainer::with_vertical_scrollbar(
                "settings-theme-library-detail-scroll",
                detail.child(
                    div()
                        .flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.0))
                        .border(px(1.0))
                        .border_color(hsla(colors.border, 1.0))
                        .p(px(16.0))
                        .text_size(px(12.0))
                        .line_height(px(17.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(self.text(cx, keys::THEME_GALLERY_PICK_HINT)),
                ),
            );
        };
        let kind = if theme.is_dark() {
            self.text(cx, keys::THEME_GALLERY_DARK)
        } else {
            self.text(cx, keys::THEME_GALLERY_LIGHT)
        };
        let is_current = theme.id == current;
        let favorite = self.library.favorites.iter().any(|id| id == &theme.id);
        let star_label = self.text(
            cx,
            if favorite {
                keys::theme_editor::THEME_GALLERY_UNFAVORITE
            } else {
                keys::theme_editor::THEME_GALLERY_FAVORITE
            },
        );
        let star_color = if favorite {
            STAR_COLOR
        } else {
            colors.muted_foreground
        };
        let favorite_theme_id = theme.id.clone();
        let mut header = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .min_w(px(0.0))
                    .truncate()
                    .text_size(px(15.0))
                    .line_height(px(20.0))
                    .font_weight(FontWeight(600.0))
                    .text_color(hsla(colors.foreground, 1.0))
                    .child(theme.name.clone()),
            )
            .child(self.library_badge(kind, false));
        if is_current {
            header =
                header.child(self.library_badge(self.text(cx, keys::THEME_GALLERY_CURRENT), true));
        }
        header = header
            .child(div().flex_1())
            .child(theme_preview_swatches(theme.terminal(), true))
            .child(
                button(
                    LIBRARY_DETAIL_STAR_ID,
                    "",
                    Variant::Outline,
                    ButtonSize::Xs,
                    ButtonState::default(),
                    self.theme,
                )
                .debug_selector(|| LIBRARY_DETAIL_STAR_ID.to_string())
                .role(Role::Button)
                .aria_label(star_label)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_favorite(favorite_theme_id.clone(), cx);
                }))
                .action_icon(STAR, hsla(star_color, 1.0), 14.0),
            );
        let preview = div()
            .id(LIBRARY_PREVIEW_ID)
            .debug_selector(|| LIBRARY_PREVIEW_ID.to_string())
            .flex_none()
            .rounded(px(8.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .overflow_hidden()
            .child(terminal_palette_preview(
                theme.terminal(),
                self.typography(cx),
            ));
        ScrollContainer::with_vertical_scrollbar(
            "settings-theme-library-detail-scroll",
            detail.child(header).child(preview).child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(17.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(self.text(cx, keys::THEME_GALLERY_PREVIEW_HINT)),
            ),
        )
    }

    fn library_badge(&self, label: String, current: bool) -> Div {
        let colors = self.theme.colors;
        div()
            .flex_none()
            .px(px(6.0))
            .py(px(2.0))
            .rounded(px(4.0))
            .border(px(1.0))
            .border_color(hsla(
                if current {
                    colors.primary
                } else {
                    colors.border
                },
                1.0,
            ))
            .text_size(px(11.0))
            .line_height(px(14.0))
            .text_color(hsla(
                if current {
                    colors.primary
                } else {
                    colors.muted_foreground
                },
                1.0,
            ))
            .child(label)
    }
}
