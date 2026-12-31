//! The settings sidebar: the grouped tabs, their headings and the focus ring
//! the arrow keys move through.
//!
//! Each measurement comes from the 800x600 reference capture of the production
//! React page at DPR 1 (the layout JSON stores CSS pixels). The sidebar keeps
//! those values instead of scaling them from the window so it stays aligned
//! with the header when a split or a dialog shrinks the area.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, FontWeight, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::ui_scale::UiTypography;

use crate::app_window::chrome::shell;

use super::search;
use super::tabs::SettingsTab;
use super::{
    SETTINGS_SIDEBAR_ID, SETTINGS_TAB_APPEARANCE_ID, SETTINGS_TAB_CONNECTION_ID,
    SETTINGS_TAB_DATA_MIGRATION_ID, SETTINGS_TAB_GENERAL_ID, SETTINGS_TAB_HIGHLIGHT_ID,
    SETTINGS_TAB_KEYMAP_ID, SETTINGS_TAB_LOCAL_SHELLS_ID, SETTINGS_TAB_LOGGING_ID,
    SETTINGS_TAB_MCP_ID, SETTINGS_TAB_NOTIFICATIONS_ID, SETTINGS_TAB_PROFILE_GROUPS_ID,
    SETTINGS_TAB_PROXIES_ID, SETTINGS_TAB_SECURITY_ID, SETTINGS_TAB_TERMINAL_ID,
    SETTINGS_TAB_UPDATES_ID, SettingsPage,
};

/// The sidebar width, its padding and the space its scrollbar takes.
const SIDEBAR_WIDTH: f32 = 192.0;
const SIDEBAR_PAD: f32 = 12.0;
/// The reference scrollbar takes 8px from the sidebar's item width.
const SIDEBAR_SCROLLBAR: f32 = 8.0;
const TAB_HEIGHT: f32 = 32.0;
const TAB_PAD_X: f32 = 8.0;
const TAB_GAP: f32 = 8.0;
const TAB_ICON: f32 = 16.0;

pub(super) fn sidebar(
    page: &mut SettingsPage,
    window: &Window,
    typography: UiTypography,
    cx: &mut Context<SettingsPage>,
) -> ScrollContainer {
    let colors = page.theme.colors;
    let sidebar_alpha = sidebar_background_alpha(page, cx);
    // The Workspace group lists the Groups page first, then Connection and the
    // proxy page, and omits the pages this window has no services for.
    let mut workspace = Vec::new();
    if page.profile_groups.is_some() {
        workspace.push((
            SETTINGS_TAB_PROFILE_GROUPS_ID,
            SettingsTab::ProfileGroups,
            keys::profile_groups::SIDEBAR,
        ));
    }
    workspace.push((
        SETTINGS_TAB_CONNECTION_ID,
        SettingsTab::Connection,
        keys::connection::SETTINGS_CONNECTION,
    ));
    if page.proxies.is_some() {
        workspace.push((
            SETTINGS_TAB_PROXIES_ID,
            SettingsTab::Proxies,
            keys::proxies::SIDEBAR,
        ));
    }
    let mut groups = div().flex().flex_col().gap(px(16.0)).child(sidebar_group(
        page,
        window,
        typography,
        keys::SETTINGS_CATEGORIES_WORKSPACE,
        &workspace,
        cx,
    ));
    groups = groups
        .child(sidebar_group(
            page,
            window,
            typography,
            keys::SETTINGS_CATEGORIES_EXPERIENCE,
            &[
                (
                    SETTINGS_TAB_APPEARANCE_ID,
                    SettingsTab::Appearance,
                    keys::SETTINGS_APPEARANCE,
                ),
                (
                    SETTINGS_TAB_TERMINAL_ID,
                    SettingsTab::Terminal,
                    keys::SETTINGS_TERMINAL,
                ),
                (
                    SETTINGS_TAB_LOCAL_SHELLS_ID,
                    SettingsTab::LocalShells,
                    keys::LOCAL_SHELLS_SIDEBAR,
                ),
                (
                    SETTINGS_TAB_HIGHLIGHT_ID,
                    SettingsTab::Highlight,
                    keys::highlight::SIDEBAR,
                ),
                (
                    SETTINGS_TAB_NOTIFICATIONS_ID,
                    SettingsTab::Notifications,
                    keys::notifications::SIDEBAR,
                ),
                (
                    SETTINGS_TAB_KEYMAP_ID,
                    SettingsTab::Keymap,
                    keys::keymap::SIDEBAR,
                ),
            ],
            cx,
        ))
        .child(sidebar_group(
            page,
            window,
            typography,
            keys::SETTINGS_CATEGORIES_DATA,
            &[
                (
                    SETTINGS_TAB_LOGGING_ID,
                    SettingsTab::Logging,
                    keys::logging_settings::SIDEBAR,
                ),
                (
                    SETTINGS_TAB_DATA_MIGRATION_ID,
                    SettingsTab::DataMigration,
                    keys::DATA_MIGRATION_SIDEBAR,
                ),
                (
                    SETTINGS_TAB_SECURITY_ID,
                    SettingsTab::Security,
                    keys::security::SIDEBAR,
                ),
                (SETTINGS_TAB_MCP_ID, SettingsTab::Mcp, keys::mcp::SIDEBAR),
            ],
            cx,
        ))
        // The Application group comes last, the way the reference sidebar
        // lists it, so every group above keeps its position.
        .child(sidebar_group(
            page,
            window,
            typography,
            keys::general::CATEGORIES_APPLICATION,
            &[
                (
                    SETTINGS_TAB_GENERAL_ID,
                    SettingsTab::General,
                    keys::general::SIDEBAR,
                ),
                (
                    SETTINGS_TAB_UPDATES_ID,
                    SettingsTab::Updates,
                    keys::updates::SETTINGS_UPDATES,
                ),
            ],
            cx,
        ));
    let sidebar = div()
        .id(SETTINGS_SIDEBAR_ID)
        .debug_selector(|| SETTINGS_SIDEBAR_ID.to_string())
        .w(px(SIDEBAR_WIDTH))
        .h_full()
        .flex_none()
        .min_h(px(0.0))
        .border_r(px(1.0))
        .border_color(hsla(colors.border, 1.0))
        .bg(hsla(colors.muted, sidebar_alpha))
        .pt(px(SIDEBAR_PAD))
        .pb(px(SIDEBAR_PAD))
        .pl(px(SIDEBAR_PAD))
        .pr(px(SIDEBAR_PAD + SIDEBAR_SCROLLBAR))
        // The production sidebar spaces groups 16px apart and the items
        // inside a group 2px apart.
        .child(groups);
    ScrollContainer::with_vertical_scrollbar("settings-sidebar-scroll", sidebar)
}

/// The sidebar's background alpha, scaled by the saved window opacity.
fn sidebar_background_alpha(page: &SettingsPage, cx: &App) -> f32 {
    let saved = page.config.read(cx).config();
    if saved.window_blur {
        (shell::content_alpha(true, saved.window_opacity_percent) * 0.35).clamp(0.12, 0.35)
    } else {
        0.3
    }
}

/// One sidebar group: the uppercase heading over the tabs it lists.
fn sidebar_group(
    page: &mut SettingsPage,
    window: &Window,
    typography: UiTypography,
    heading_key: TranslationKey,
    tabs: &[(&'static str, SettingsTab, TranslationKey)],
    cx: &mut Context<SettingsPage>,
) -> Div {
    let colors = page.theme.colors;
    let heading = search::text(page.locale.read(cx), heading_key);
    let mut items = div().flex().flex_col().gap(px(2.0));
    for (id, tab, label_key) in tabs {
        items = items.child(sidebar_tab(
            page, window, typography, id, *tab, *label_key, cx,
        ));
    }
    div()
        .flex()
        .flex_col()
        .child(group_heading(colors, heading))
        .child(items)
}

/// The uppercase title above one sidebar group.
fn group_heading(colors: tterm_ui::tokens::palette::Colors, label: String) -> Div {
    div()
        .px(px(TAB_PAD_X))
        .mb(px(4.0))
        .text_size(px(10.0))
        .line_height(px(14.0))
        .font_weight(FontWeight(600.0))
        .text_color(hsla(colors.muted_foreground, 1.0))
        .child(label.to_uppercase())
}

fn sidebar_tab(
    page: &mut SettingsPage,
    window: &Window,
    typography: UiTypography,
    id: &'static str,
    tab: SettingsTab,
    label_key: TranslationKey,
    cx: &mut Context<SettingsPage>,
) -> Stateful<Div> {
    let colors = page.theme.colors;
    let (window_blur, opacity_percent) = {
        let saved = page.config.read(cx).config();
        (saved.window_blur, saved.window_opacity_percent)
    };
    let selected_alpha = if window_blur {
        (shell::content_alpha(true, opacity_percent) * 0.72).clamp(0.25, 0.72)
    } else {
        1.0
    };
    let label = search::text(page.locale.read(cx), label_key);
    let label_size = typography.px(13.0);
    let label_line = typography.px(18.2);
    let selected = page.active_tab == tab;
    let focus = page.tab_focus(tab);
    let key_focused = focus.is_focused(window) && window.last_input_was_keyboard();
    let foreground = if selected {
        colors.foreground
    } else {
        colors.muted_foreground
    };
    let mut tab_view = div()
        .id(id)
        .debug_selector(move || id.to_string())
        .relative()
        .h(px(TAB_HEIGHT))
        .w_full()
        .flex()
        .items_center()
        .gap(px(TAB_GAP))
        .px(px(TAB_PAD_X))
        .rounded(px(6.0))
        .cursor_pointer()
        .track_focus(&focus)
        .role(Role::Tab)
        .aria_selected(selected)
        .aria_label(label.clone())
        .text_color(hsla(foreground, 1.0))
        .text_size(label_size)
        .line_height(label_line)
        .font_weight(FontWeight(500.0))
        .when(selected, |tab_view| {
            tab_view.bg(hsla(colors.background, selected_alpha))
        })
        .when(!selected, |tab_view| {
            tab_view
                .hover(|style| {
                    style
                        .bg(hsla(colors.background, 0.6))
                        .text_color(hsla(colors.foreground, 1.0))
                })
                .focus(|style| style.text_color(hsla(colors.foreground, 1.0)))
        })
        .on_click(cx.listener(move |this, _, window, cx| {
            this.select_tab(tab, window, cx);
        }))
        .on_key_down(
            cx.listener(move |this, event: &gpui_kit::KeyDownEvent, window, cx| {
                let next = match event.keystroke.key.as_str() {
                    "enter" | "space" => tab,
                    "down" => this.next_tab(tab, true),
                    "up" => this.next_tab(tab, false),
                    "home" => this.first_tab(),
                    "end" => SettingsTab::Updates,
                    _ => return,
                };
                this.select_tab(next, window, cx);
                cx.stop_propagation();
                window.prevent_default();
            }),
        )
        .action_icon_if(!selected, tab.icon(), hsla(foreground, 1.0), TAB_ICON)
        .child(div().min_w(px(0.0)).truncate().child(label));
    if key_focused {
        tab_view = tab_view
            .bg(hsla(colors.background, selected_alpha))
            .shadow(focus_ring_shadow(hsla(colors.ring, 1.0)));
    }
    tab_view
}

/// CSS paints `ring-2` outside the element; GPUI's spread shadow gives the
/// same hollow contour without changing the tab's layout.
fn focus_ring_shadow(ring: gpui_kit::Hsla) -> Vec<gpui_kit::BoxShadow> {
    vec![
        gpui_kit::BoxShadow::new(px(0.0), px(0.0), ring)
            .blur_radius(px(0.0))
            .spread_radius(px(2.0)),
    ]
}
