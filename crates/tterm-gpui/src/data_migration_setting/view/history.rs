use super::common::*;
use super::*;

impl DataMigrationSetting {
    pub(super) fn history_view(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let title = self.text(cx, keys::DATA_MIGRATION_HISTORY_TITLE);
        let description = self.text(cx, keys::DATA_MIGRATION_HISTORY_DESCRIPTION);
        let mut view = div()
            .id(HISTORY_VIEW_ID)
            .debug_selector(|| HISTORY_VIEW_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(card_heading(self.theme, title, description))
            .children(self.confirmation_card(cx));
        if self.history.is_empty() {
            view = view.child(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(self.text(cx, keys::DATA_MIGRATION_HISTORY_EMPTY)),
            );
            return view;
        }
        let entries: Vec<_> = self
            .history
            .iter()
            .map(|entry| {
                (
                    entry.path.clone(),
                    entry.file_name.clone(),
                    entry.size_bytes,
                    entry.modified_at,
                )
            })
            .collect();
        for (path, name, size, modified) in entries {
            let arguments = [("name", ArgumentValue::Text(&name))];
            let inspect_label = self.translated(cx, keys::DATA_MIGRATION_USE_BACKUP, &arguments);
            let delete_label = self.translated(cx, keys::DATA_MIGRATION_DELETE_BACKUP, &arguments);
            let open_path = path.clone();
            let open_name = name.clone();
            let delete_path = path.clone();
            let delete_name = name.clone();
            view = view.child(
                card(self.theme)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight(500.0))
                                    .child(name),
                            )
                            .child(hint(
                                self.theme,
                                format!("{} · {}", format_timestamp(modified), format_size(size)),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(4.0))
                            .child(action_button(
                                self.theme,
                                format!("settings-data-migration-history-open-{open_path}"),
                                inspect_label,
                                Variant::Outline,
                                self.busy.is_some(),
                                cx,
                                move |this, window, cx| {
                                    this.open_history_for_import(
                                        open_path.clone(),
                                        open_name.clone(),
                                        window,
                                        cx,
                                    )
                                },
                            ))
                            .child(action_button(
                                self.theme,
                                format!("settings-data-migration-history-delete-{delete_path}"),
                                delete_label,
                                Variant::Ghost,
                                self.busy.is_some(),
                                cx,
                                move |this, _, cx| {
                                    this.request_delete_history(
                                        delete_path.clone(),
                                        delete_name.clone(),
                                        cx,
                                    )
                                },
                            )),
                    ),
            );
        }
        view
    }
}
