//! Settings section and row layout matching
//! `src/components/SettingsDialog/SettingsLayout.tsx`.

use crate::components::animated_icon::AnimatedIconExt as _;
use crate::components::card::card;
use crate::tokens::gpui::hsla;
use crate::tokens::theme::Theme;
use crate::tokens::ui_scale::UiTypography;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Div, FontWeight, InteractiveElement, ParentElement, Stateful, Styled, div, px,
    transparent_black,
};

/// The content of one settings section: a heading with an optional icon and
/// description, followed by its rows.
pub struct SettingsSectionSpec {
    /// The element identity, and the debug selector the section is found by.
    pub id: &'static str,
    pub icon: Option<&'static [u8]>,
    pub title: String,
    pub description: Option<String>,
    pub theme: Theme,
    pub typography: UiTypography,
}

/// `SettingsSection`: `space-y-3` around a heading and a `space-y-2` row list.
pub fn settings_section(spec: SettingsSectionSpec, children: Vec<AnyElement>) -> Stateful<Div> {
    let SettingsSectionSpec {
        id,
        icon: icon_data,
        title,
        description,
        theme,
        typography,
    } = spec;
    let colors = theme.colors;
    let (title_size, title_line) = typography.sm();
    let (body_size, _) = typography.xs();
    let muted = hsla(colors.muted_foreground, 1.0);
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .items_start()
                .gap(px(8.0))
                .when_some(icon_data, |this, data| {
                    this.child(
                        div()
                            .mt(px(2.0))
                            .flex_none()
                            .text_color(muted)
                            .id("section-icon")
                            .action_icon(data, muted, 16.0),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(title_size)
                                .line_height(title_line)
                                .font_weight(FontWeight(600.0))
                                .text_color(hsla(colors.foreground, 1.0))
                                .child(title),
                        )
                        .when_some(description, |this, description| {
                            this.child(
                                div()
                                    .mt(px(4.0))
                                    .text_size(body_size)
                                    // `leading-5` is a rem value, so it follows
                                    // the interface scale.
                                    .line_height(typography.px(20.0))
                                    .text_color(muted)
                                    .child(description),
                            )
                        }),
                ),
        )
        .child(div().flex().flex_col().gap(px(8.0)).children(children))
}

/// The content of one settings row: a title with an optional description and
/// icon, an optional trailing action, and optional body content below.
pub struct SettingsRowSpec {
    /// The element identity, and the debug selector the row is found by.
    pub id: &'static str,
    pub title: String,
    pub description: Option<String>,
    pub icon: Option<&'static [u8]>,
    pub action: Option<AnyElement>,
    pub body: Option<AnyElement>,
    pub theme: Theme,
    pub typography: UiTypography,
}

/// `SettingsRow`: a card with `CardContent`'s padding and no visible border.
pub fn settings_row(spec: SettingsRowSpec) -> Stateful<Div> {
    let SettingsRowSpec {
        id,
        title,
        description,
        icon: icon_data,
        action,
        body,
        theme,
        typography,
    } = spec;
    let colors = theme.colors;
    let (title_size, title_line) = typography.sm();
    let (body_size, _) = typography.xs();
    let muted = hsla(colors.muted_foreground, 1.0);
    // Opaque themes keep `border-transparent` so the row still shows the
    // card behind it; a glass row keeps a soft border to hold its edge over a
    // blurred wallpaper.
    let border = if theme.card_alpha() < 1.0 {
        hsla(colors.border, 0.45)
    } else {
        transparent_black()
    };
    card(theme)
        .id(id)
        .debug_selector(move || id.to_string())
        .border_color(border)
        .p(px(16.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(16.0))
                .child(
                    div()
                        .flex()
                        .min_w_0()
                        .items_start()
                        .gap(px(12.0))
                        .when_some(icon_data, |this, data| {
                            this.child(div().mt(px(2.0)).flex_none().id("row-icon").action_icon(
                                data,
                                hsla(colors.foreground, 1.0),
                                16.0,
                            ))
                        })
                        .child(
                            div()
                                .flex()
                                .min_w_0()
                                .flex_col()
                                .child(
                                    div()
                                        .text_size(title_size)
                                        .line_height(title_line)
                                        .font_weight(FontWeight(500.0))
                                        .text_color(hsla(colors.foreground, 1.0))
                                        .child(title),
                                )
                                .when_some(description, |this, description| {
                                    this.child(
                                        div()
                                            .mt(px(4.0))
                                            .text_size(body_size)
                                            .line_height(typography.px(20.0))
                                            .text_color(muted)
                                            .child(description),
                                    )
                                }),
                        ),
                )
                .children(action.map(|action| div().flex_none().child(action))),
        )
        .children(body.map(|body| div().mt(px(16.0)).child(body)))
}
