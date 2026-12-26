use super::common::*;
use super::*;
use crate::settings::data_migration::BusyAction;
use gpui_kit::component::Disableable as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use tterm_core::sync::collapsed_tabs::CollapsedTabsSyncScope;
use tterm_ui::components::icons::{CHEVRON_DOWN, INFO, ROTATE_CCW, TRIANGLE_ALERT, icon};
use tterm_ui::components::switch::{SwitchState, switch};
use tterm_ui::tokens::gpui::hsla;

/// The two interval controls are located by these names in automation.
const PUSH_SELECT_ID: &str = "settings-data-migration-sync-push-select";
const PULL_SELECT_ID: &str = "settings-data-migration-sync-pull-select";
const INFO_ALERT_ID: &str = "settings-data-migration-sync-info";
const FAILURE_ALERT_ID: &str = "settings-data-migration-sync-last-failed";
const UNCONFIGURED_NOTE_ID: &str = "settings-data-migration-sync-unconfigured";

impl DataMigrationSetting {
    pub(super) fn sync_card(&mut self, configured: bool, cx: &mut Context<Self>) -> Div {
        let title = self.text(cx, keys::DATA_MIGRATION_SYNC_TITLE);
        let description = self.text(cx, keys::DATA_MIGRATION_SYNC_DESCRIPTION);
        let mut card = card(self.theme).flex().flex_col().gap(px(12.0));
        if !configured {
            return card
                .child(card_heading(self.theme, title, description))
                .child(
                    div()
                        .id(UNCONFIGURED_NOTE_ID)
                        .debug_selector(|| UNCONFIGURED_NOTE_ID.to_string())
                        .child(hint(
                            self.theme,
                            self.text(cx, keys::DATA_MIGRATION_SYNC_NOT_CONFIGURED),
                        )),
                );
        }
        let Some(sync) = &self.sync else {
            return card
                .child(card_heading(self.theme, title, description))
                .child(loading_text(self.theme));
        };
        let enabled = sync.settings.enabled;
        let push_interval = sync.settings.push_interval_secs;
        let pull_interval = sync.settings.pull_interval_mins;
        let collapsed_tabs = sync.settings.selection.collapsed_tabs;
        let collapsed_scope = sync.settings.selection.collapsed_tabs_scope;
        let last_error = sync.last_error.clone();
        let last_synced = sync.last_synced_at;
        let header_switch = self.sync_switch(enabled, cx);
        card = card.child(heading_with_switch(
            self.theme,
            title,
            description,
            header_switch,
        ));
        if !enabled {
            return card;
        }
        let mut categories = div().grid().grid_cols(2).gap(px(6.0));
        for category in SyncCategory::ALL {
            categories = categories.child(self.sync_category_row(category, cx));
        }
        card = card.child(categories);
        if collapsed_tabs {
            let pinned = collapsed_scope == CollapsedTabsSyncScope::Pinned;
            let disabled = self.busy.is_some();
            let scope_label = self.text(cx, keys::DATA_MIGRATION_SYNC_COLLAPSED_SCOPE);
            let pinned_label = self.text(cx, keys::DATA_MIGRATION_SYNC_COLLAPSED_SCOPE_PINNED);
            let all_label = self.text(cx, keys::DATA_MIGRATION_SYNC_COLLAPSED_SCOPE_ALL);
            let row = div()
                .flex()
                .gap(px(4.0))
                .child(choice_chip_with_window(
                    self.theme,
                    "sync-collapsed-scope-pinned",
                    pinned_label,
                    pinned,
                    disabled,
                    cx,
                    |this, window, cx| {
                        this.set_sync_collapsed_scope(CollapsedTabsSyncScope::Pinned, window, cx);
                    },
                ))
                .child(choice_chip_with_window(
                    self.theme,
                    "sync-collapsed-scope-all",
                    all_label,
                    !pinned,
                    disabled,
                    cx,
                    |this, window, cx| {
                        this.set_sync_collapsed_scope(CollapsedTabsSyncScope::All, window, cx);
                    },
                ));
            card = card.child(field(self.theme, scope_label, row.into_any_element()));
        }
        let busy = self.busy.is_some();
        let push_select = self.interval_select(
            PUSH_SELECT_ID,
            push_interval,
            self.push_interval_options(cx),
            busy,
            cx,
            |this, value, window, cx| this.set_sync_push_interval(value, window, cx),
        );
        let pull_select = self.interval_select(
            PULL_SELECT_ID,
            pull_interval,
            self.pull_interval_options(cx),
            busy,
            cx,
            |this, value, window, cx| this.set_sync_pull_interval(value, window, cx),
        );
        let mut intervals = div().grid().grid_cols(2).gap(px(10.0));
        intervals = intervals
            .child(field(
                self.theme,
                self.text(cx, keys::DATA_MIGRATION_SYNC_PUSH_INTERVAL),
                push_select,
            ))
            .child(field(
                self.theme,
                self.text(cx, keys::DATA_MIGRATION_SYNC_PULL_INTERVAL),
                pull_select,
            ));
        card = card.child(intervals);
        card = card.child(hint(
            self.theme,
            self.text(cx, keys::DATA_MIGRATION_SYNC_INTERVAL_HINT),
        ));
        card = card.child(self.sync_info_alert(cx));
        if let Some(error) = last_error {
            card = card.child(self.sync_failure_alert(error, cx));
        } else if let Some(last_synced) = last_synced {
            card = card.child(self.sync_last_synced(last_synced, cx));
        }
        card.child(self.sync_actions(cx))
    }

    fn sync_switch(&self, enabled: bool, cx: &mut Context<Self>) -> Div {
        let entity = cx.entity().downgrade();
        let label = self.text(cx, keys::DATA_MIGRATION_SYNC_TITLE);
        div().child(
            switch(
                "settings-data-migration-sync-enabled",
                SwitchState {
                    checked: enabled,
                    disabled: self.busy.is_some(),
                    ..SwitchState::default()
                },
                self.theme,
                move |checked, _, window, app| {
                    let _ = entity.update(app, |this, cx| {
                        if this
                            .sync
                            .as_ref()
                            .is_some_and(|sync| sync.settings.enabled != checked)
                        {
                            this.toggle_sync_enabled(window, cx);
                        }
                    });
                },
            )
            .debug_selector(|| "settings-data-migration-sync-enabled".to_string())
            .aria_label(label),
        )
    }

    fn sync_category_row(
        &mut self,
        category: SyncCategory,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let checked = self.sync_category_value(category);
        let label = self.text(cx, category.label_key());
        category_chip(
            self.theme,
            format!("settings-data-migration-sync-{category:?}"),
            label,
            checked,
            self.busy.is_some(),
            cx,
            move |this, window, cx| this.toggle_sync_category(category, window, cx),
        )
    }

    /// The two interval menus show the stored value and write the chosen one
    /// back through the existing sync settings action.
    fn interval_select(
        &self,
        id: &'static str,
        selected: u32,
        options: [(u32, String); 4],
        disabled: bool,
        cx: &mut Context<Self>,
        on_select: impl Fn(&mut Self, u32, &mut Window, &mut Context<Self>) + Clone + 'static,
    ) -> AnyElement {
        let colors = self.theme.colors;
        let current = options
            .iter()
            .find(|(value, _)| *value == selected)
            .map(|(_, label)| label.clone())
            .unwrap_or_else(|| options[0].1.clone());
        let entity = cx.entity().downgrade();
        let trigger = Button::new(format!("{id}-control"))
            .h(px(36.0))
            .w_full()
            .px(px(10.0))
            .rounded(px(6.0))
            .border_color(hsla(colors.input, 1.0))
            .bg(hsla(colors.background, 1.0))
            .text_color(hsla(colors.foreground, 1.0))
            .text_size(px(12.0))
            .font_weight(FontWeight(400.0))
            .disabled(disabled)
            .accessibility_label(current.clone())
            .child(
                div()
                    .flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(div().min_w(px(0.0)).truncate().child(current))
                    .child(icon(CHEVRON_DOWN, hsla(colors.muted_foreground, 1.0), 16.0)),
            )
            .dropdown_menu(move |mut menu, _, _| {
                for (value, label) in &options {
                    let value = *value;
                    let entity = entity.clone();
                    let on_select = on_select.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label.clone())
                            .checked(value == selected)
                            .on_click(move |_, window, app| {
                                if disabled {
                                    return;
                                }
                                let _ = entity.update(app, |this, cx| {
                                    on_select(this, value, window, cx);
                                });
                            }),
                    );
                }
                menu
            });
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .w_full()
            .when(disabled, |this| this.opacity(0.5))
            .child(trigger)
            .into_any_element()
    }

    fn push_interval_options(&self, cx: &App) -> [(u32, String); 4] {
        [
            (30, self.interval_seconds_label(cx, 30)),
            (60, self.interval_seconds_label(cx, 60)),
            (300, self.interval_minutes_label(cx, 5)),
            (900, self.interval_minutes_label(cx, 15)),
        ]
    }

    fn pull_interval_options(&self, cx: &App) -> [(u32, String); 4] {
        [
            (5, self.interval_minutes_label(cx, 5)),
            (15, self.interval_minutes_label(cx, 15)),
            (30, self.interval_minutes_label(cx, 30)),
            (60, self.interval_minutes_label(cx, 60)),
        ]
    }

    fn interval_seconds_label(&self, cx: &App, seconds: u32) -> String {
        self.translated(
            cx,
            keys::DATA_MIGRATION_SYNC_SECONDS,
            &[("count", ArgumentValue::Number(f64::from(seconds)))],
        )
    }

    fn interval_minutes_label(&self, cx: &App, minutes: u32) -> String {
        self.translated(
            cx,
            keys::DATA_MIGRATION_SYNC_MINUTES,
            &[("count", ArgumentValue::Number(f64::from(minutes)))],
        )
    }

    fn sync_info_alert(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let notes = [
            self.text(cx, keys::DATA_MIGRATION_SYNC_FIRST_SYNC_NOTE),
            self.text(cx, keys::DATA_MIGRATION_SYNC_LOCAL_ONLY_NOTE),
            self.text(cx, keys::DATA_MIGRATION_SYNC_PASSWORD_NOTE),
        ];
        let mut copy = div().flex().min_w(px(0.0)).flex_1().flex_col().gap(px(4.0));
        for note in notes {
            copy = copy.child(
                div()
                    .text_size(px(11.0))
                    .line_height(px(16.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(note),
            );
        }
        let alpha = self.theme.card_alpha();
        div()
            .id(INFO_ALERT_ID)
            .debug_selector(|| INFO_ALERT_ID.to_string())
            .p(px(10.0))
            .flex()
            .items_start()
            .gap(px(8.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, if alpha < 1.0 { 0.55 } else { 1.0 }))
            .bg(hsla(colors.card, alpha))
            .text_color(hsla(colors.card_foreground, 1.0))
            .role(Role::Alert)
            .child(icon(INFO, hsla(colors.muted_foreground, 1.0), 16.0))
            .child(copy)
    }

    fn sync_failure_alert(&self, error: String, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let title = self.text(cx, keys::DATA_MIGRATION_SYNC_LAST_FAILED);
        div()
            .id(FAILURE_ALERT_ID)
            .debug_selector(|| FAILURE_ALERT_ID.to_string())
            .p(px(10.0))
            .flex()
            .items_start()
            .gap(px(8.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.destructive, 0.4))
            .bg(hsla(colors.destructive, 0.1))
            .role(Role::Alert)
            .child(icon(TRIANGLE_ALERT, hsla(colors.destructive, 1.0), 16.0))
            .child(
                div()
                    .flex()
                    .min_w(px(0.0))
                    .flex_1()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .line_height(px(16.0))
                            .font_weight(FontWeight(600.0))
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .line_height(px(16.0))
                            .text_color(hsla(colors.foreground, 1.0))
                            .child(error),
                    ),
            )
    }

    fn sync_last_synced(&self, timestamp: i64, cx: &mut Context<Self>) -> Div {
        let colors = self.theme.colors;
        let text = self.translated(
            cx,
            keys::DATA_MIGRATION_SYNC_LAST_SYNCED_AT,
            &[("time", ArgumentValue::Text(&format_timestamp(timestamp)))],
        );
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(colors.success, 1.0))
                    .child("✓"),
            )
            .child(hint(self.theme, text))
    }

    fn sync_actions(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.busy.is_some();
        let syncing = self.busy == Some(BusyAction::Sync);
        let label = if syncing {
            self.text(cx, keys::DATA_MIGRATION_SYNC_SYNCING)
        } else {
            self.text(cx, keys::DATA_MIGRATION_SYNC_NOW)
        };
        let muted = hsla(self.theme.colors.muted_foreground, 1.0);
        let now = button(
            SYNC_NOW_BUTTON_ID,
            "",
            Variant::Outline,
            ButtonSize::Sm,
            ButtonState {
                disabled: busy,
                ..ButtonState::default()
            },
            self.theme,
        )
        .aria_label(label.clone())
        .debug_selector(|| SYNC_NOW_BUTTON_ID.to_string())
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(icon(ROTATE_CCW, muted, 14.0))
                .child(label),
        );
        let now = if busy {
            now
        } else {
            now.on_click(cx.listener(|this, _, window, cx| this.sync_now_or_unlock(window, cx)))
        };
        div().flex().items_center().gap(px(6.0)).child(now).child(
            action_button(
                self.theme,
                SYNC_RESET_BUTTON_ID,
                self.text(cx, keys::DATA_MIGRATION_SYNC_RESET),
                Variant::Ghost,
                busy,
                cx,
                |this, _, cx| this.request_reset_sync(cx),
            )
            .ml_auto(),
        )
    }
}

/// Puts the enable switch at the right of the heading and description, as the
/// React card does, without changing the shared heading helper for other
/// cards.
fn heading_with_switch(theme: Theme, title: String, description: String, control: Div) -> Div {
    div()
        .flex()
        .items_start()
        .justify_between()
        .gap(px(12.0))
        .child(
            card_heading(theme, title, description)
                .flex_1()
                .min_w(px(0.0)),
        )
        .child(control)
}
