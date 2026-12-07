//! Searchable overflow menu for sessions already owned by the workspace.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, Hsla, MouseButton, Subscription, Window, div, px,
};
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::workspace::tab::TabType;
use tterm_core::workspace::tab_icons::ResolvedTabIcon;
use tterm_ui::components::icons::{SETTINGS, WAYPOINTS, X, icon};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::components::tab_icons::{TabIconGlyphProps, tab_icon_glyph};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::palette::Colors;

use super::{Locale, Prototype, WindowTab};

pub(super) enum TabPicker {
    Tabs {
        field: Entity<InputState>,
        _events: Subscription,
    },
    Launcher(Entity<super::shell_launcher::search::LauncherSearch>),
}

/// Only display and search fields are retained, never the connection credentials.
pub(super) struct ConnectionLabel {
    terms: String,
    host: String,
}

impl ConnectionLabel {
    fn matches(&self, number: usize, title: &str, normalized_query: &str) -> bool {
        format!("{number} {title} {}", self.terms)
            .to_lowercase()
            .contains(normalized_query)
    }

    pub(super) fn new_parts(kind: &str, options: Option<&PtyConnectionOptions>) -> Self {
        let name = options
            .and_then(|o| o.profile_name.as_deref())
            .unwrap_or("");
        let user = options.and_then(|o| o.username.as_deref()).unwrap_or("");
        let host = options.and_then(|o| o.host.as_deref()).unwrap_or("");
        let port = options.and_then(|o| o.port);
        Self {
            terms: format!(
                "{kind} {host} {user} {name} {}",
                port.map(|p| p.to_string()).unwrap_or_default()
            ),
            host: match port {
                Some(port) if !host.is_empty() && port != 22 => format!("{host}:{port}"),
                _ => host.to_owned(),
            },
        }
    }
}

fn text(locale: &Locale, key: TranslationKey) -> String {
    locale.text(key).unwrap_or_else(|_| key.as_str().to_owned())
}

impl WindowTab {
    pub(super) fn display_title(&self, locale: &Locale) -> String {
        resolve_display_title(
            self.program_title.borrow().clone(),
            &self.saved.title,
            self.has_custom_title(),
            self.restored,
            &self.saved.tab_type,
            self.fallback_key,
            locale,
        )
    }
}

/// Chooses the label a tab shows: the name the user gave it, else the running
/// program, else a known name for an SSH or restored tab, else the localized
/// kind of session.
fn resolve_display_title(
    program_title: Option<String>,
    saved_title: &str,
    custom_title: bool,
    restored: bool,
    tab_type: &TabType,
    fallback_key: TranslationKey,
    locale: &Locale,
) -> String {
    if custom_title {
        let named = saved_title.trim();
        if !named.is_empty() {
            return named.to_owned();
        }
    }
    program_title
        .or_else(|| {
            (restored || *tab_type == TabType::Ssh)
                .then(|| saved_title.trim())
                .filter(|title| !title.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| text(locale, fallback_key))
}

/// What activating a search result does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowTarget {
    /// Focus a session card by its strip id.
    Session(usize),
    /// Open the singleton tunnels page.
    Tunnels,
    /// Open the singleton settings page.
    Settings,
}

struct Row {
    target: RowTarget,
    number: Option<usize>,
    title: String,
    host: String,
    pane: bool,
    matches_card: bool,
    /// The icon the row leads with beside its title.
    icon: Option<RowIcon>,
}

/// The icon a picker row leads with: a session tab's resolved icon, or a
/// singleton page's own glyph.
enum RowIcon {
    Tab {
        icon: ResolvedTabIcon,
        local_badge: bool,
    },
    Page(&'static [u8]),
}

impl Row {
    /// A card row for one of the singleton pages.
    fn page(number: usize, title: String, target: RowTarget, glyph: &'static [u8]) -> Self {
        Self {
            target,
            number: Some(number),
            title,
            host: String::new(),
            pane: false,
            matches_card: true,
            icon: Some(RowIcon::Page(glyph)),
        }
    }

    /// Whether a page row's number or localized title contains the query.
    fn matches(&self, query: &str) -> bool {
        query.is_empty()
            || format!("{} {}", self.number.unwrap_or(0), self.title)
                .to_lowercase()
                .contains(query)
    }

    fn selector(&self) -> String {
        let number = self.number.unwrap_or(0);
        match self.target {
            RowTarget::Session(id) if self.pane => format!("tab-picker-pane-{id}"),
            RowTarget::Session(id) => format!("tab-picker-card-{number}-{id}"),
            RowTarget::Tunnels => format!("tab-picker-card-{number}-tunnels"),
            RowTarget::Settings => format!("tab-picker-card-{number}-settings"),
        }
    }
}

/// One row's leading icon, at the size the strip draws its tab icons.
fn row_icon(mark: RowIcon, fallback_color: Hsla, colors: Colors) -> AnyElement {
    match mark {
        RowIcon::Tab { icon, local_badge } => tab_icon_glyph(TabIconGlyphProps {
            icon: &icon.icon,
            color: &icon.color,
            fallback_color,
            size: 13.0,
            local_badge,
            badge_fg: hsla(colors.background, 1.0),
            badge_bg: hsla(colors.foreground, 1.0),
        }),
        RowIcon::Page(glyph) => icon(glyph, fallback_color, 13.0).into_any_element(),
    }
}

fn first_target(rows: &[Row]) -> Option<RowTarget> {
    let first = rows.first()?;
    if !first.pane && first.matches_card {
        return Some(first.target);
    }
    rows.iter().find(|row| row.pane).map(|row| row.target)
}

impl Prototype {
    fn matching_rows(&self, query: &str, cx: &App) -> Vec<Row> {
        let query = query.trim().to_lowercase();
        let mut rows = Vec::new();
        let cards = self.splits.card_active_ids();
        for (index, active) in cards.iter().copied().enumerate() {
            let number = index + 1;
            let Some(tab) = self.tabs.get(active) else {
                continue;
            };
            let title = tab.display_title(self.ui.locale.read(cx));
            let host = tab.search.host.clone();
            let matches_card = query.is_empty() || tab.search.matches(number, &title, &query);
            let pane_ids = self.splits.card_panes(active);
            let icon = self.picker_icon(active, &pane_ids, cx);
            let mut panes = Vec::new();
            if pane_ids.len() > 1 {
                for pane in pane_ids {
                    let Some(pane_tab) = self.tabs.get(pane) else {
                        continue;
                    };
                    let pane_title = pane_tab.display_title(self.ui.locale.read(cx));
                    let pane_matches =
                        query.is_empty() || pane_tab.search.matches(number, &pane_title, &query);
                    if pane_matches {
                        panes.push((pane, pane_title, pane_tab.search.host.clone()));
                    }
                }
            }
            if !query.is_empty() && !matches_card && panes.is_empty() {
                continue;
            }
            rows.push(Row {
                target: RowTarget::Session(active),
                number: Some(number),
                title,
                host,
                pane: false,
                matches_card,
                icon,
            });
            for (id, title, host) in panes {
                rows.push(Row {
                    target: RowTarget::Session(id),
                    number: None,
                    title,
                    host,
                    pane: true,
                    matches_card: false,
                    icon: self.picker_icon(id, &[id], cx),
                });
            }
        }
        let tunnel_open = self.tunnel_page_is_open();
        if tunnel_open {
            let row = Row::page(
                cards.len() + 1,
                self.tunnel_page_title(cx),
                RowTarget::Tunnels,
                WAYPOINTS,
            );
            if row.matches(&query) {
                rows.push(row);
            }
        }
        if self.settings_tab_is_open() {
            let number = cards.len() + usize::from(tunnel_open) + 1;
            let row = Row::page(
                number,
                self.settings_text(cx, keys::SETTINGS_TITLE),
                RowTarget::Settings,
                SETTINGS,
            );
            if row.matches(&query) {
                rows.push(row);
            }
        }
        rows
    }

    /// A session row's leading icon, when the tab shows one.
    fn picker_icon(&self, id: usize, pane_ids: &[usize], cx: &App) -> Option<RowIcon> {
        self.resolved_tab_icon(id, pane_ids, cx)
            .map(|(icon, local_badge)| RowIcon::Tab { icon, local_badge })
    }

    /// Whether a search result is the one the window currently shows.
    fn row_is_active(&self, target: RowTarget) -> bool {
        match target {
            RowTarget::Tunnels => self.tunnel_page_is_open(),
            RowTarget::Settings => self.settings_is_open(),
            RowTarget::Session(id) => {
                !self.settings_is_open()
                    && !self.tunnel_page_is_open()
                    && id == self.tabs.active_id()
            }
        }
    }

    /// Activates a search result and dismisses the picker.
    fn activate_picker_target(
        &mut self,
        target: RowTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.picker = None;
        match target {
            RowTarget::Session(id) => self.select_tab(id, window, cx),
            RowTarget::Tunnels => self.open_tunnel_page(window, cx),
            RowTarget::Settings => self.open_settings(window, cx),
        }
    }

    pub(super) fn open_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let field = cx.new(|cx| InputState::new(window, cx));
        let placeholder = text(self.ui.locale.read(cx), keys::TAB_SEARCH);
        field.update(cx, |state, cx| {
            state.set_placeholder(placeholder, window, cx);
            state.focus(window, cx);
        });
        let events = cx.subscribe_in(
            &field,
            window,
            |this, field, event, window, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => {
                    let rows = this.matching_rows(&field.read(cx).value(), cx);
                    if let Some(target) = first_target(&rows) {
                        this.activate_picker_target(target, window, cx);
                    }
                }
                _ => {}
            },
        );
        self.picker = Some(TabPicker::Tabs {
            field,
            _events: events,
        });
        cx.notify();
    }

    pub(super) fn dismiss_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.picker = None;
        self.tabs
            .active()
            .view
            .read(cx)
            .focus_handle()
            .focus(window, cx);
        cx.notify();
    }

    pub(super) fn picker_panel(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let field = match self.picker.as_ref()? {
            TabPicker::Tabs { field, .. } => field.clone(),
            TabPicker::Launcher(panel) => {
                return Some(div().absolute().inset_0().child(panel.clone()));
            }
        };
        let query = field.read(cx).value();
        let rows = self.matching_rows(&query, cx);
        let locale = self.ui.locale.read(cx);
        let theme = self.ui.theme;
        let colors = theme.colors;
        let mut results = div()
            .id("tab-picker-results")
            .overflow_y_scroll()
            .max_h((window.viewport_size().height - px(105.)).min(px(366.)));
        if rows.is_empty() {
            results = results.child(div().p_2().child(text(locale, keys::TAB_NO_MATCH)));
        }
        for (row_index, row) in rows.into_iter().enumerate() {
            let row_selector = row.selector();
            let target = row.target;
            let number = row.number;
            let pane = row.pane;
            let active = self.row_is_active(target);
            let icon = row
                .icon
                .map(|icon| row_icon(icon, hsla(colors.popover_foreground, 1.0), colors));
            results = results.child(
                div()
                    .id(("tab-picker-row", row_index))
                    .debug_selector(move || row_selector.clone())
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .h(px(32.))
                    .rounded_sm()
                    .cursor_pointer()
                    .when(pane, |row| row.pl_6())
                    .when(active, |row| row.bg(hsla(colors.tab_active, 1.)))
                    .hover(|style| style.bg(hsla(colors.tab_hover, 1.)))
                    .child(
                        div()
                            .text_color(hsla(colors.muted_foreground, 1.))
                            .child(number.map(|number| number.to_string()).unwrap_or_default()),
                    )
                    .when_some(icon, |row, icon| row.child(icon))
                    .child(div().flex_1().min_w_0().truncate().child(row.title))
                    .child(div().truncate().child(row.host))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.activate_picker_target(target, window, cx);
                    })),
            );
        }
        let clear = text(locale, keys::TAB_CLEAR);
        let search = div()
            .flex()
            .items_center()
            .child(div().flex_1().min_w_0().child(input(
                &field,
                InputOptions {
                    theme: Some(theme),
                    ..Default::default()
                },
            )))
            .when(!query.is_empty(), |header| {
                let tooltip_label = clear.clone();
                header.child(
                    div()
                        .id("tab-picker-clear")
                        .aria_label(clear.clone())
                        .size(px(20.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(3.))
                        .cursor_pointer()
                        .hover(|style| style.bg(hsla(colors.muted, 1.)))
                        .tooltip(move |window, cx| {
                            Tooltip::new(tooltip_label.clone()).build(window, cx)
                        })
                        .child(icon(X, hsla(colors.muted_foreground, 1.), 12.))
                        .on_click(cx.listener(move |_, _, window, cx| {
                            field.update(cx, |state, cx| {
                                state.set_value("", window, cx);
                                state.focus(window, cx);
                            });
                        })),
                )
            });
        let viewport = window.viewport_size().width;
        let width = (viewport * 0.7).min(px(320.));
        let left = (self.overflow.trigger_right() - width)
            .min(viewport - width - px(8.))
            .max(px(8.));
        let panel = div()
            .id("tab-picker-panel")
            .absolute()
            .top(px(40.))
            .left(left)
            .w(width)
            .p_1()
            .rounded_md()
            .border_1()
            .border_color(hsla(colors.border, 1.))
            .bg(hsla(colors.popover, 1.))
            .text_color(hsla(colors.popover_foreground, 1.))
            .text_sm()
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(search)
            .child(results);
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .capture_key_down(cx.listener(
                    |this, event: &gpui_kit::KeyDownEvent, window, cx| {
                        if event.keystroke.key == "escape" && !event.prefer_character_input {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.dismiss_picker(window, cx);
                        }
                    },
                ))
                .on_any_mouse_down(
                    cx.listener(|this, _, window, cx| this.dismiss_picker(window, cx)),
                )
                .child(panel),
        )
    }
}

#[cfg(test)]
mod tests {
    use tterm_core::i18n::language::Language;

    use super::*;

    fn row(target: RowTarget, number: Option<usize>, pane: bool, matches_card: bool) -> Row {
        Row {
            target,
            number,
            title: String::new(),
            host: String::new(),
            pane,
            matches_card,
            icon: None,
        }
    }

    #[test]
    fn display_titles_prefer_a_name_the_user_gave_the_program_then_a_saved_name() {
        let en = Locale::new(Language::En);
        let zh = Locale::new(Language::Zh);
        // An SSH tab shows its profile name before an OSC title arrives.
        assert_eq!(
            resolve_display_title(
                None,
                "Nightly Jobs",
                false,
                false,
                &TabType::Ssh,
                keys::TAB_SSH,
                &en
            ),
            "Nightly Jobs"
        );
        // A restored local tab keeps its saved title, trimmed.
        assert_eq!(
            resolve_display_title(
                None,
                "  Work  ",
                false,
                true,
                &TabType::Terminal,
                keys::TAB_TERMINAL,
                &en,
            ),
            "Work"
        );
        // The running program overrides a name nobody set by hand.
        assert_eq!(
            resolve_display_title(
                Some("vim".into()),
                "Work",
                false,
                true,
                &TabType::Terminal,
                keys::TAB_TERMINAL,
                &en,
            ),
            "vim"
        );
        // A name the user gave the tab outranks the program's own title.
        assert_eq!(
            resolve_display_title(
                Some("vim".into()),
                " Work ",
                true,
                false,
                &TabType::Terminal,
                keys::TAB_TERMINAL,
                &en,
            ),
            "Work"
        );
        // A fresh local shell with no saved title still localizes.
        assert_eq!(
            resolve_display_title(
                None,
                "",
                false,
                false,
                &TabType::Terminal,
                keys::TAB_TERMINAL,
                &en,
            ),
            "Terminal"
        );
        assert_eq!(
            resolve_display_title(
                None,
                "   ",
                false,
                false,
                &TabType::Terminal,
                keys::TAB_TERMINAL,
                &zh,
            ),
            "终端"
        );
        // A quick SSH connection with no profile name falls back to the kind.
        assert_eq!(
            resolve_display_title(None, "", false, false, &TabType::Ssh, keys::TAB_SSH, &zh),
            "SSH"
        );
    }

    #[test]
    fn enter_prefers_a_matching_card_over_a_matching_pane() {
        let rows = vec![
            row(RowTarget::Tunnels, Some(3), false, true),
            row(RowTarget::Session(7), None, true, false),
        ];
        assert_eq!(first_target(&rows), Some(RowTarget::Tunnels));

        let rows = vec![
            row(RowTarget::Session(1), Some(1), false, false),
            row(RowTarget::Session(2), None, true, false),
        ];
        assert_eq!(first_target(&rows), Some(RowTarget::Session(2)));
        assert_eq!(first_target(&[]), None);
    }

    #[test]
    fn page_rows_match_by_position_and_localized_title() {
        let en = Locale::new(Language::En);
        let zh = Locale::new(Language::Zh);
        let tunnels = Row::page(
            3,
            text(&en, keys::tunnels::TITLE),
            RowTarget::Tunnels,
            WAYPOINTS,
        );
        let settings = Row::page(
            4,
            text(&zh, keys::SETTINGS_TITLE),
            RowTarget::Settings,
            SETTINGS,
        );
        assert_eq!(tunnels.selector(), "tab-picker-card-3-tunnels");
        assert_eq!(settings.selector(), "tab-picker-card-4-settings");
        assert!(tunnels.matches(""));
        assert!(tunnels.matches("3"));
        assert!(tunnels.matches(&text(&en, keys::tunnels::TITLE).to_lowercase()));
        assert!(!tunnels.matches("settings"));
        assert!(settings.matches("4"));
        assert!(settings.matches(&text(&zh, keys::SETTINGS_TITLE).to_lowercase()));
        assert!(!settings.matches("port"));
    }

    #[test]
    fn searches_tab_position_title_and_public_connection_fields_but_not_credentials() {
        let options = PtyConnectionOptions {
            host: Some("Build.Example".into()),
            port: Some(2222),
            username: Some("Builder".into()),
            profile_name: Some("Nightly Jobs".into()),
            password: Some("password-marker".into()),
            private_key_passphrase: Some("passphrase-marker".into()),
            private_key_path: Some("keypath-marker".into()),
            ..PtyConnectionOptions::default()
        };
        let label = ConnectionLabel::new_parts("ssh", Some(&options));
        assert_eq!(label.host, "Build.Example:2222");
        for query in [
            "",
            "13",
            "mixed title",
            "ssh",
            "build.example",
            "2222",
            "builder",
            "nightly jobs",
        ] {
            assert!(label.matches(13, "Mixed Title", query), "{query}");
        }
        for query in [
            "14",
            "password-marker",
            "passphrase-marker",
            "keypath-marker",
        ] {
            assert!(!label.matches(13, "Mixed Title", query), "{query}");
        }
    }
}
