//! Searchable overflow menu for sessions already owned by the workspace.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, Entity, MouseButton, Subscription, Window, div, px};
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::tokens::gpui::hsla;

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
        self.program_title
            .borrow()
            .clone()
            .or_else(|| {
                self.restored
                    .then(|| self.saved.title.trim())
                    .filter(|title| !title.is_empty())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| text(locale, self.fallback_key))
    }
}

struct Row {
    id: usize,
    number: Option<usize>,
    title: String,
    host: String,
    pane: bool,
    matches_card: bool,
}

fn first_target(rows: &[Row]) -> Option<usize> {
    let first = rows.first()?;
    if !first.pane && first.matches_card {
        return Some(first.id);
    }
    rows.iter().find(|row| row.pane).map(|row| row.id)
}

impl Prototype {
    fn matching_rows(&self, query: &str, cx: &App) -> Vec<Row> {
        let query = query.trim().to_lowercase();
        let mut rows = Vec::new();
        for (index, active) in self.splits.card_active_ids().into_iter().enumerate() {
            let number = index + 1;
            let Some(tab) = self.tabs.get(active) else {
                continue;
            };
            let title = tab.display_title(self.ui.locale.read(cx));
            let host = tab.search.host.clone();
            let matches_card = query.is_empty() || tab.search.matches(number, &title, &query);
            let mut panes = Vec::new();
            let pane_ids = self.splits.card_panes(active);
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
                id: active,
                number: Some(number),
                title,
                host,
                pane: false,
                matches_card,
            });
            for (id, title, host) in panes {
                rows.push(Row {
                    id,
                    number: None,
                    title,
                    host,
                    pane: true,
                    matches_card: false,
                });
            }
        }
        rows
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
                    if let Some(id) = first_target(&rows) {
                        this.picker = None;
                        this.select_tab(id, window, cx);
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
            let id = row.id;
            let number = row.number;
            let row_selector = if row.pane {
                format!("tab-picker-pane-{id}")
            } else {
                format!("tab-picker-card-{}-{id}", number.unwrap_or(0))
            };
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
                    .when(row.pane, |row| row.pl_6())
                    .when(id == self.tabs.active_id(), |row| {
                        row.bg(hsla(colors.tab_active, 1.))
                    })
                    .hover(|style| style.bg(hsla(colors.tab_hover, 1.)))
                    .child(
                        div()
                            .text_color(hsla(colors.muted_foreground, 1.))
                            .child(number.map(|number| number.to_string()).unwrap_or_default()),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(row.title))
                    .child(div().truncate().child(row.host))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.picker = None;
                        this.select_tab(id, window, cx);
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
                header.child(
                    div()
                        .id("tab-picker-clear")
                        .aria_label(clear)
                        .px_2()
                        .cursor_pointer()
                        .child("×")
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
    use super::*;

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
