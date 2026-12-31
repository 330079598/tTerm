//! The tab chrome shared by session cards and the singleton page tabs.
//!
//! React draws every tab with `.tab-item`, `.tab-pane-count` and
//! `.tab-close`, so the geometry, colours and accessible names live here
//! rather than being copied into each route.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Div, ElementId, FontWeight, Hsla, MouseButton, Role, Stateful,
    StatefulInteractiveElement, Window, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationRequest;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::icons::{MAXIMIZE_2, X, icon};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use crate::app::window::remote::remote_editor_tabs::FrontTab;
use crate::app::window::{Locale, Prototype, WindowTab};

/// How tabs sit in the title bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app::window) enum TabCardStyle {
    /// Every tab has its own card fill, separating tabs from each other.
    Cards,
    /// Inactive tabs blend into the title bar while the active tab keeps its
    /// card fill.
    Floating,
}

impl TabCardStyle {
    /// Parses the stored `tab_style` configuration string.
    pub(in crate::app::window) fn from_config(value: &str) -> Self {
        if value == "floating" {
            Self::Floating
        } else {
            Self::Cards
        }
    }
}

/// The visual tokens one tab card uses for its active or inactive state.
///
/// The active tab keeps its original `tab_active` fill without extra borders or
/// shadows. `Cards` gives inactive tabs their `tab_background` fill; `Floating`
/// blends inactive tabs transparently into the title bar with dimmed text.
pub(in crate::app::window) struct TabCardChrome {
    pub(in crate::app::window) background: Hsla,
    pub(in crate::app::window) foreground: Hsla,
    pub(in crate::app::window) hover_background: Hsla,
    pub(in crate::app::window) hover_foreground: Hsla,
    pub(in crate::app::window) number_opacity: f32,
}

/// Resolves the active or inactive chrome for a tab card in `theme`.
pub(in crate::app::window) fn tab_card_chrome(
    theme: Theme,
    style: TabCardStyle,
    active: bool,
    tab_alpha: f32,
) -> TabCardChrome {
    let colors = theme.colors;
    let (background, foreground, number_opacity, hover_foreground) = if active {
        (
            hsla(colors.tab_active, tab_alpha),
            hsla(colors.foreground, 1.),
            0.72,
            hsla(colors.foreground, 1.),
        )
    } else {
        match style {
            TabCardStyle::Cards => (
                hsla(colors.tab_background, tab_alpha),
                hsla(colors.foreground, 0.8),
                0.55,
                hsla(colors.foreground, 0.8),
            ),
            TabCardStyle::Floating => (
                gpui_kit::transparent_black(),
                hsla(colors.foreground, 0.56),
                0.42,
                hsla(colors.foreground, 0.88),
            ),
        }
    };
    TabCardChrome {
        background,
        foreground,
        hover_background: hsla(colors.tab_hover, tab_alpha),
        hover_foreground,
        number_opacity,
    }
}

/// Adaptive tabs measure the full title. A fixed card lets it shrink to an ellipsis.
pub(in crate::app::window) fn session_title(
    id: usize,
    label: String,
    active: bool,
    typography: UiTypography,
) -> Div {
    let selector = format!("tab-card-title-{id}-{label}");
    div()
        .debug_selector(move || selector.clone())
        .min_w_0()
        .flex_grow(1.)
        .truncate()
        .text_size(typography.body().0)
        .when(active, |label| label.font_weight(FontWeight(500.)))
        .child(label)
}

/// The per-card values a close button needs from the tab that owns it.
pub(in crate::app::window) struct CloseButtonSpec {
    /// The element id the route keeps for its automation selectors.
    pub id: ElementId,
    /// The debug selector the automation tests click.
    pub selector: String,
    /// Whether the card owns the window, which keeps the button visible.
    pub active: bool,
    /// The hover group of the card that reveals the button.
    pub group: String,
    /// The localized "Close tab" accessible name and tooltip.
    pub label: String,
}

/// Builds one tab's close button. The caller attaches the click handler.
pub(in crate::app::window) fn tab_close_button(
    spec: CloseButtonSpec,
    theme: Theme,
) -> Stateful<Div> {
    let muted = hsla(theme.colors.muted, 0.82);
    let tooltip_label = spec.label.clone();
    let CloseButtonSpec {
        id,
        selector,
        active,
        group,
        label,
    } = spec;
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .size(px(18.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.))
        .when(!active, move |button| {
            button
                .opacity(0.)
                .group_hover(group, |style| style.opacity(1.))
        })
        .hover(move |style| style.bg(muted))
        .role(Role::Button)
        .aria_label(label.clone())
        .tooltip(move |window, cx| Tooltip::new(tooltip_label.clone()).build(window, cx))
        .action_icon(X, hsla(theme.colors.muted_foreground, 1.), 12.)
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
}

/// Builds a session card's close button. The caller attaches the click
/// handler, which knows the tab to close.
pub(in crate::app::window) fn session_tab_close_button(
    id: usize,
    active: bool,
    group: String,
    label: String,
    theme: Theme,
) -> Stateful<Div> {
    tab_close_button(
        CloseButtonSpec {
            id: ("close-session-tab", id).into(),
            selector: format!("close-session-tab-{id}"),
            active,
            group,
            label,
        },
        theme,
    )
}

/// The end of a card, where its mark and its close button share one slot.
///
/// React's `.tab-end` puts both in the same grid cell, so the mark stands in
/// the close button's place and gives way to it while the card is hovered, as
/// an unsaved file's dot does in an editor. The slot keeps its 18 px width
/// whether or not the tab has a mark, so the title never shifts as they swap.
pub(in crate::app::window) fn tab_end_slot(
    group: String,
    mark: Option<AnyElement>,
    close: Stateful<Div>,
) -> Div {
    let slot = div()
        .relative()
        .size(px(18.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center();
    let Some(mark) = mark else {
        return slot.child(close);
    };
    // The close button paints last so it stays the hit target, as the button
    // after the marks in `TabItem.tsx` does.
    slot.child(
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .group_hover(group, |marks| marks.opacity(0.))
            .child(mark),
    )
    .child(close)
}

/// The accessible name of a split card's pane-count badge.
pub(in crate::app::window) fn pane_count_aria_label(
    locale: &Locale,
    pane_count: usize,
    zoomed: bool,
) -> String {
    let count = locale
        .translate(
            TranslationRequest::new(keys::window::WORKSPACE_PANE_COUNT).count(pane_count as f64),
        )
        .unwrap_or_else(|_| pane_count.to_string());
    if !zoomed {
        return count;
    }
    let zoomed_label = locale
        .translate(TranslationRequest::new(keys::window::WORKSPACE_PANE_ZOOMED))
        .unwrap_or_else(|_| keys::window::WORKSPACE_PANE_ZOOMED.as_str().to_owned());
    format!("{count}, {zoomed_label}")
}

/// Builds the badge a split card shows for its pane count.
pub(in crate::app::window) fn pane_count_badge(
    id: usize,
    pane_count: usize,
    zoomed: bool,
    label: String,
    theme: Theme,
) -> Stateful<Div> {
    let muted_foreground = hsla(theme.colors.muted_foreground, 1.);
    let tooltip_label = label.clone();
    div()
        .id(("tab-pane-count", id))
        .debug_selector(move || format!("tab-card-pane-count-{id}"))
        .h(px(15.))
        .px(px(4.))
        .rounded(px(4.))
        .bg(hsla(theme.colors.muted, 0.8))
        .text_color(muted_foreground)
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(2.))
        .text_size(px(10.))
        .line_height(px(15.))
        .aria_label(label.clone())
        .tooltip(move |window, cx| Tooltip::new(tooltip_label.clone()).build(window, cx))
        .when(zoomed, |badge| {
            badge.child(icon(MAXIMIZE_2, muted_foreground, 9.))
        })
        .child(pane_count.to_string())
}

/// The top horizontal indicator bar painted on an active tab when enabled.
pub(in crate::app::window) fn tab_active_indicator(selector: String, theme: Theme) -> Div {
    div()
        .debug_selector(move || selector.clone())
        .absolute()
        .top_0()
        .left(px(5.))
        .right(px(5.))
        .h(px(2.5))
        .bg(hsla(theme.colors.tab_active_border, 1.))
}

/// The per-card values the singleton page routes hand to [`page_tab_card`].
pub(in crate::app::window) struct PageTabSpec {
    /// The card's element and debug selector id.
    pub id: &'static str,
    /// The hover group its close button watches.
    pub group: &'static str,
    /// The card's place in the strip, from 1.
    pub number: usize,
    /// Whether the page owns the window.
    pub active: bool,
    /// Whether the active card paints the top horizontal indicator bar.
    pub show_active_indicator: bool,
    /// Whether inactive tabs render as separate cards or blend into the bar.
    pub style: TabCardStyle,
    /// The fixed width when the tab bar uses the standard width mode.
    pub width: Option<u16>,
    /// The Lucide icon the page shows.
    pub icon_data: &'static [u8],
    /// The localized page title.
    pub label: String,
    /// The close button, already wired to the route's close handler.
    pub close_button: Stateful<Div>,
    /// The nudge flash, painted only while the page is the active tab.
    pub flash: Option<Div>,
}

/// Builds a singleton page's tab with the same chrome as a session card.
pub(in crate::app::window) fn page_tab_card(
    spec: PageTabSpec,
    theme: Theme,
    tab_alpha: f32,
) -> Stateful<Div> {
    let chrome = tab_card_chrome(theme, spec.style, spec.active, tab_alpha);
    let flash = spec.flash;
    let title_selector = format!("tab-card-title-{}-{}", spec.id, spec.label);
    let number_selector = format!("tab-card-number-{}-{}", spec.number, spec.id);
    let foreground = chrome.foreground;
    div()
        .id(spec.id)
        .debug_selector(move || spec.id.to_string())
        .group(spec.group)
        .relative()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(6.))
        .h(px(30.))
        .pl(px(9.))
        .pr(px(7.))
        .rounded(px(5.))
        // React's .tab-item keeps a 1px transparent border, which is what
        // insets the active indicator by one more pixel.
        .border(px(1.))
        .border_color(gpui_kit::transparent_black())
        .min_w(px(96.))
        .max_w(px(220.))
        .text_color(foreground)
        .cursor_pointer()
        .bg(chrome.background)
        .when(!spec.active, |tab| {
            tab.hover(move |style| {
                style
                    .bg(chrome.hover_background)
                    .text_color(chrome.hover_foreground)
            })
        })
        .when_some(spec.width, |tab, width| {
            let width = px(f32::from(width));
            tab.w(width).min_w(width).max_w(width)
        })
        .when(spec.active, |tab| {
            tab.children(flash).when(spec.show_active_indicator, |tab| {
                tab.child(tab_active_indicator(
                    format!("{}-active-indicator", spec.id),
                    theme,
                ))
            })
        })
        .child(
            div()
                .debug_selector(move || number_selector.clone())
                .min_w(px(12.))
                .text_size(px(11.))
                .opacity(chrome.number_opacity)
                .child(spec.number.to_string()),
        )
        .child(icon(spec.icon_data, foreground, 13.))
        .child(
            div()
                .debug_selector(move || title_selector.clone())
                .min_w_0()
                .flex_1()
                .truncate()
                .text_size(px(13.))
                .when(spec.active, |title| title.font_weight(FontWeight(500.)))
                .child(spec.label),
        )
        .child(spec.close_button)
}

/// The per-card values the strip derives before it builds a session card.
pub(in crate::app::window) struct SessionCardSpec {
    pub(in crate::app::window) id: usize,
    pub(in crate::app::window) position: usize,
    pub(in crate::app::window) width: Option<u16>,
    pub(in crate::app::window) closable: bool,
    pub(in crate::app::window) page_open: bool,
    pub(in crate::app::window) close_label: String,
    pub(in crate::app::window) offset: f32,
    pub(in crate::app::window) hidden: bool,
}

impl Prototype {
    /// Activates a tab card, or flashes it when it already owns the window.
    ///
    /// Clicking the card in front must not wake its panes, focus its editor,
    /// mark the workspace dirty or reload a page: the user asked for the tab
    /// they can already see. Every other card takes its normal selection
    /// route, which leaves whatever was in front and saves the change.
    pub(in crate::app::window) fn activate_front_tab(
        &mut self,
        tab: FrontTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.front_tab() == tab {
            self.nudge_active_tab(cx);
            return;
        }
        match tab {
            FrontTab::Session(id) => self.select_tab(id, window, cx),
            FrontTab::RemoteEditor(id) => self.select_remote_editor(id, window, cx),
            FrontTab::Tunnels => self.open_tunnel_page(window, cx),
            FrontTab::Settings => self.open_settings(window, cx),
        }
    }

    /// Drains the OSC 0/2 title a program set and returns the label the card
    /// shows.
    ///
    /// Tauri never wires a program's own title to the tab bar, so the label
    /// follows the shell's directory and command instead. Draining the slot
    /// stops the output wake from repainting for it over and over.
    pub(in crate::app::window) fn card_label(&self, tab: &WindowTab, cx: &Context<Self>) -> String {
        if let Ok(mut pending) = tab.title.lock() {
            drop(pending.take());
        }
        self.tab_label(tab, self.ui.locale.read(cx))
    }
}

#[cfg(test)]
mod tests {
    use tterm_core::i18n::language::Language;

    use super::*;

    #[test]
    fn pane_count_label_pluralizes_in_english() {
        let locale = Locale::new(Language::En);
        assert_eq!(pane_count_aria_label(&locale, 1, false), "1 pane");
        assert_eq!(pane_count_aria_label(&locale, 2, false), "2 panes");
        assert_eq!(
            pane_count_aria_label(&locale, 2, true),
            "2 panes, A pane is maximized"
        );
    }

    #[test]
    fn pane_count_label_localizes_in_chinese() {
        let locale = Locale::new(Language::Zh);
        assert_eq!(pane_count_aria_label(&locale, 2, false), "2 个分屏");
        assert_eq!(
            pane_count_aria_label(&locale, 2, true),
            "2 个分屏, 有分屏已最大化"
        );
    }

    #[test]
    fn active_tab_chrome_matches_each_tab_style() {
        for theme in [
            tterm_ui::tokens::palette::DARK,
            tterm_ui::tokens::palette::LIGHT,
        ] {
            let active = tab_card_chrome(theme, TabCardStyle::Floating, true, 1.0);
            let cards_active = tab_card_chrome(theme, TabCardStyle::Cards, true, 1.0);
            let floating_inactive = tab_card_chrome(theme, TabCardStyle::Floating, false, 1.0);
            let cards_inactive = tab_card_chrome(theme, TabCardStyle::Cards, false, 1.0);

            assert_eq!(active.background, cards_active.background);
            assert_eq!(active.background, hsla(theme.colors.tab_active, 1.0));
            assert_eq!(floating_inactive.background.a, 0.0);
            assert_eq!(
                cards_inactive.background,
                hsla(theme.colors.tab_background, 1.0)
            );
            assert!(active.foreground.a > cards_inactive.foreground.a);
            assert!(cards_inactive.foreground.a > floating_inactive.foreground.a);
            assert!(active.number_opacity > cards_inactive.number_opacity);
        }
    }
}
