//! Searchable overflow menu for sessions already owned by the workspace.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, Entity, Hsla, Subscription, Window, div, px,
};
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::workspace::remote_file_editor::connection_label;
use tterm_core::workspace::tab::TabConnection;
use tterm_core::workspace::tab_icons::ResolvedTabIcon;
use tterm_ui::components::icons::{FILE_PEN, SETTINGS, WAYPOINTS, icon};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::search_input::{SearchClearButton, SearchInputOptions, search_input};
use tterm_ui::components::tab_icons::{TabIconGlyphProps, tab_icon_glyph};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::palette::Colors;

use crate::app::window::remote::remote_editor_tabs::FrontTab;
use crate::app::window::tabs::tab_titles::tab_title;
use crate::app::window::{Locale, Prototype, WindowTab};

#[cfg(test)]
#[path = "picker_tests.rs"]
mod window_tests;

pub(in crate::app::window) enum TabPicker {
    Tabs {
        field: Entity<InputState>,
        _events: Subscription,
    },
    Launcher(Entity<crate::app::window::connections::shell_launcher::search::LauncherSearch>),
}

/// Only display and search fields are retained, never the connection credentials.
pub(in crate::app::window) struct ConnectionLabel {
    terms: String,
    host: String,
}

impl ConnectionLabel {
    fn matches(&self, number: usize, title: &str, normalized_query: &str) -> bool {
        format!("{number} {title} {}", self.terms)
            .to_lowercase()
            .contains(normalized_query)
    }

    pub(in crate::app::window) fn new_parts(
        kind: &str,
        options: Option<&PtyConnectionOptions>,
    ) -> Self {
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

    /// The label of a remote editor's row.
    ///
    /// Its filter also reads the file's path, so a row can be found by the
    /// folder it lives in as well as by its name.
    fn for_remote_file(connection: Option<&TabConnection>, path: &str) -> Self {
        let Some(connection) = connection else {
            return Self {
                terms: format!("remote-file-editor {path}"),
                host: String::new(),
            };
        };
        let host = connection.host.as_deref().unwrap_or("");
        let user = connection.username.as_deref().unwrap_or("");
        let name = connection.profile_name.as_deref().unwrap_or("");
        let port = connection
            .port
            .map(|port| port.to_string())
            .unwrap_or_default();
        Self {
            terms: format!("remote-file-editor {host} {user} {name} {port} {path}"),
            host: connection_label(connection).unwrap_or_default(),
        }
    }
}

fn text(locale: &Locale, key: TranslationKey) -> String {
    locale.text(key).unwrap_or_else(|_| key.as_str().to_owned())
}

impl WindowTab {
    /// The tab's own title: what its card shows while no command runs.
    ///
    /// A title a program sets over OSC 0/2 is never part of it, matching the
    /// WebView, which keeps that title away from the tab bar.
    pub(in crate::app::window) fn display_title(&self, locale: &Locale) -> String {
        tab_title(
            &self.saved,
            self.has_custom_title(),
            self.fallback_key,
            locale,
        )
    }
}

struct Row {
    /// The tab activating this row brings in front.
    target: FrontTab,
    number: Option<usize>,
    title: String,
    host: String,
    /// A row for one pane of a split card, listed under the card's row.
    pane: bool,
    /// The row matched by itself, not only through one of its panes.
    matched: bool,
    /// The icon the row leads with beside its title.
    icon: Option<RowIcon>,
}

/// The icon a picker row leads with: a session tab's resolved icon, or a
/// page or editor row's own glyph.
enum RowIcon {
    Tab {
        icon: ResolvedTabIcon,
        local_badge: bool,
    },
    Glyph(&'static [u8]),
}

impl Row {
    /// A card row for one of the singleton pages.
    fn page(number: usize, title: String, target: FrontTab, glyph: &'static [u8]) -> Self {
        Self {
            target,
            number: Some(number),
            title,
            host: String::new(),
            pane: false,
            matched: true,
            icon: Some(RowIcon::Glyph(glyph)),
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
            FrontTab::Session(id) if self.pane => format!("tab-picker-pane-{id}"),
            FrontTab::Session(id) => format!("tab-picker-card-{number}-{id}"),
            FrontTab::RemoteEditor(id) => {
                format!("tab-picker-card-{number}-remote-editor-{id}")
            }
            FrontTab::Tunnels => format!("tab-picker-card-{number}-tunnels"),
            FrontTab::Settings => format!("tab-picker-card-{number}-settings"),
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
        RowIcon::Glyph(glyph) => icon(glyph, fallback_color, 13.0).into_any_element(),
    }
}

fn first_target(rows: &[Row]) -> Option<FrontTab> {
    let first = rows.first()?;
    if !first.pane && first.matched {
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
            let matched = query.is_empty() || tab.search.matches(number, &title, &query);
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
            if !query.is_empty() && !matched && panes.is_empty() {
                continue;
            }
            rows.push(Row {
                target: FrontTab::Session(active),
                number: Some(number),
                title,
                host,
                pane: false,
                matched,
                icon,
            });
            for (id, title, host) in panes {
                rows.push(Row {
                    target: FrontTab::Session(id),
                    number: None,
                    title,
                    host,
                    pane: true,
                    matched: false,
                    icon: self.picker_icon(id, &[id], cx),
                });
            }
        }
        let editors = self.remote_editors.ids().collect::<Vec<_>>();
        for (offset, id) in editors.iter().copied().enumerate() {
            let Some(entry) = self.remote_editors.get(id) else {
                continue;
            };
            let number = cards.len() + offset + 1;
            let title = entry.view.read(cx).file_name().to_owned();
            let search =
                ConnectionLabel::for_remote_file(entry.saved.connection.as_ref(), &entry.path(cx));
            if !search.matches(number, &title, &query) {
                continue;
            }
            rows.push(Row {
                target: FrontTab::RemoteEditor(id),
                number: Some(number),
                title,
                host: search.host.clone(),
                pane: false,
                matched: true,
                icon: Some(RowIcon::Glyph(FILE_PEN)),
            });
        }
        let tunnel_open = self.tunnel_tab_is_open();
        let settings_number = cards.len() + editors.len() + usize::from(tunnel_open) + 1;
        if tunnel_open {
            let row = Row::page(
                settings_number - 1,
                self.tunnel_page_title(cx),
                FrontTab::Tunnels,
                WAYPOINTS,
            );
            if row.matches(&query) {
                rows.push(row);
            }
        }
        if self.settings_tab_is_open() {
            let row = Row::page(
                settings_number,
                self.settings_text(cx, keys::SETTINGS_TITLE),
                FrontTab::Settings,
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

    /// Puts the keyboard back on the tab that owns the content area.
    ///
    /// A session pane, a remote editor that may still be reading its file and
    /// the two page tabs each keep the keyboard somewhere of their own.
    pub(in crate::app::window) fn focus_front_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.front_tab() {
            FrontTab::Session(id) => {
                if let Some(tab) = self.tabs.get(id) {
                    tab.view.read(cx).focus_handle().focus(window, cx);
                }
            }
            FrontTab::RemoteEditor(id) => {
                if let Some(entry) = self.remote_editors.get(id) {
                    entry
                        .view
                        .update(cx, |view, cx| view.restore_focus(window, cx));
                }
            }
            FrontTab::Tunnels => self.ui.tunnel_page.focus(window, cx),
            FrontTab::Settings => self
                .ui
                .settings_page
                .update(cx, |page, cx| page.focus(window, cx)),
        }
    }

    /// Activates a search result and dismisses the picker.
    ///
    /// Choosing the tab that is already in front flashes it, as clicking its
    /// card does, and the picker's own field had the keyboard, so the tab gets
    /// it back either way.
    fn activate_picker_target(
        &mut self,
        target: FrontTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.front_tab();
        self.picker = None;
        self.activate_front_tab(target, window, cx);
        if self.front_tab() == before {
            self.focus_front_tab(window, cx);
        }
        cx.notify();
    }

    pub(in crate::app::window) fn open_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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

    /// Opens the tab picker, or closes it when its list is already showing.
    pub(in crate::app::window) fn toggle_tab_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.picker, Some(TabPicker::Tabs { .. })) {
            self.dismiss_picker(window, cx);
        } else {
            self.open_picker(window, cx);
        }
    }

    pub(in crate::app::window) fn dismiss_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.picker = None;
        self.focus_front_tab(window, cx);
        cx.notify();
    }

    pub(in crate::app::window) fn picker_panel(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let field = match self.picker.as_ref()? {
            TabPicker::Tabs { field, .. } => field.clone(),
            TabPicker::Launcher(panel) => {
                return Some(
                    div()
                        .absolute()
                        .inset_0()
                        .debug_selector(|| "launcher-search-panel".to_string())
                        .child(panel.clone()),
                );
            }
        };
        let query = field.read(cx).value();
        let rows = self.matching_rows(&query, cx);
        let locale = self.ui.locale.read(cx);
        let theme = self.ui.theme;
        let colors = theme.colors;
        let mut results = div()
            .id("tab-picker-results")
            .max_h((window.viewport_size().height - px(105.)).min(px(366.)));
        if rows.is_empty() {
            results = results.child(div().p_2().child(text(locale, keys::TAB_NO_MATCH)));
        }
        for (row_index, row) in rows.into_iter().enumerate() {
            let row_selector = row.selector();
            let target = row.target;
            let number = row.number;
            let pane = row.pane;
            let active = self.front_tab() == target;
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
        let clear_label = text(locale, keys::TAB_CLEAR);
        let target = field.clone();
        let clear = (!query.is_empty()).then(|| SearchClearButton {
            id: "tab-picker-clear",
            aria_label: clear_label,
            on_click: Box::new(cx.listener(move |_, _: &ClickEvent, window, cx| {
                target.update(cx, |state, cx| {
                    state.set_value("", window, cx);
                    state.focus(window, cx);
                });
            })),
        });
        let search = search_input(
            &field,
            SearchInputOptions {
                height: 32.0,
                ..SearchInputOptions::new(theme)
            },
            clear,
        );
        let viewport = window.viewport_size().width;
        let width = (viewport * 0.7).min(px(320.));
        let toolbar_trigger = self
            .has_toolbar_tab_picker(cx)
            .then(|| self.tab_picker_trigger_bounds.get())
            .flatten();
        let (left, top) = match toolbar_trigger {
            Some(trigger) => {
                let max_left = (viewport - width - px(8.)).max(px(8.));
                (
                    trigger.left().clamp(px(8.), max_left),
                    (trigger.bottom() + px(4.)).max(px(40.)),
                )
            }
            None => (
                (self.overflow.trigger_right() - width)
                    .min(viewport - width - px(8.))
                    .max(px(8.)),
                px(40.),
            ),
        };
        let panel = div()
            .id("tab-picker-panel")
            .debug_selector(|| "tab-picker-panel".to_string())
            .absolute()
            .top(top)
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
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .child(search)
            .child(ScrollContainer::with_vertical_scrollbar(
                "tab-picker-results",
                results,
            ));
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
    use tterm_core::workspace::tab::{ConnectionType, Tab, TabConnection, TabType};

    use super::*;

    fn row(target: FrontTab, number: Option<usize>, pane: bool, matched: bool) -> Row {
        Row {
            target,
            number,
            title: String::new(),
            host: String::new(),
            pane,
            matched,
            icon: None,
        }
    }

    #[test]
    fn a_tabs_title_prefers_its_name_then_its_shell_then_the_localized_kind() {
        let en = Locale::new(Language::En);
        let zh = Locale::new(Language::Zh);
        // An SSH tab shows its profile name.
        let ssh = Tab::new("1", "Nightly Jobs", TabType::Ssh);
        assert_eq!(tab_title(&ssh, false, keys::TAB_SSH, &en), "Nightly Jobs");
        // A name the user gave the tab wins, trimmed.
        let mut named = Tab::new("1", " Work ", TabType::Terminal);
        named.set_auto_title(Some(false));
        assert_eq!(tab_title(&named, true, keys::TAB_TERMINAL, &en), "Work");
        // An automatically named local tab shows the directory it saved.
        let mut local = Tab::new("1", "tTerm", TabType::Terminal);
        local.set_auto_title(Some(true));
        local.set_shell_name(Some("zsh".to_string()));
        let mut connection = TabConnection::default();
        connection.set_connection_type(Some(ConnectionType::Terminal));
        connection.set_cwd(Some("/work/tTerm".to_string()));
        local.set_connection(Some(connection));
        assert_eq!(tab_title(&local, false, keys::TAB_TERMINAL, &en), "tTerm");
        // Until its shell reports a directory, it shows the shell's name.
        let mut fresh = Tab::new("1", "", TabType::Terminal);
        fresh.set_auto_title(Some(true));
        fresh.set_shell_name(Some("zsh".to_string()));
        assert_eq!(tab_title(&fresh, false, keys::TAB_TERMINAL, &en), "zsh");
        // A tab with neither a name nor a shell still localizes.
        let empty = Tab::new("1", "", TabType::Terminal);
        assert_eq!(tab_title(&empty, false, keys::TAB_TERMINAL, &zh), "终端");
        // A quick SSH connection with no profile name falls back to the kind.
        let quick = Tab::new("1", "  ", TabType::Ssh);
        assert_eq!(tab_title(&quick, false, keys::TAB_SSH, &zh), "SSH");
    }

    #[test]
    fn enter_prefers_a_matching_card_over_a_matching_pane() {
        let rows = vec![
            row(FrontTab::Tunnels, Some(3), false, true),
            row(FrontTab::Session(7), None, true, false),
        ];
        assert_eq!(first_target(&rows), Some(FrontTab::Tunnels));

        let rows = vec![
            row(FrontTab::Session(1), Some(1), false, false),
            row(FrontTab::Session(2), None, true, false),
        ];
        assert_eq!(first_target(&rows), Some(FrontTab::Session(2)));
        assert_eq!(first_target(&[]), None);
    }

    #[test]
    fn page_rows_match_by_position_and_localized_title() {
        let en = Locale::new(Language::En);
        let zh = Locale::new(Language::Zh);
        let tunnels = Row::page(
            3,
            text(&en, keys::tunnels::TITLE),
            FrontTab::Tunnels,
            WAYPOINTS,
        );
        let settings = Row::page(
            4,
            text(&zh, keys::SETTINGS_TITLE),
            FrontTab::Settings,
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
    fn a_remote_file_searches_its_path_and_its_public_connection_fields() {
        let mut connection = TabConnection::default();
        connection.set_profile_name(Some("Production".to_string()));
        connection.set_host(Some("files.example".to_string()));
        connection.set_username(Some("deploy".to_string()));
        connection.set_port(Some(2222));
        let label = ConnectionLabel::for_remote_file(Some(&connection), "/srv/app/config.toml");
        assert_eq!(label.host, "Production");
        for query in [
            "",
            "3",
            "config.toml",
            "/srv/app",
            "config",
            "production",
            "files.example",
            "deploy",
            "2222",
        ] {
            assert!(label.matches(3, "config.toml", query), "{query}");
        }
        for query in ["4", "settings", "password"] {
            assert!(!label.matches(3, "config.toml", query), "{query}");
        }
        let missing = ConnectionLabel::for_remote_file(None, "/srv/app/config.toml");
        assert!(missing.host.is_empty());
        assert!(missing.matches(3, "config.toml", "/srv/app"));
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
