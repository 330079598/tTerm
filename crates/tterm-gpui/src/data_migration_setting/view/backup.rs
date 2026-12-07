use super::common::*;
use super::*;

impl DataMigrationSetting {
    pub(super) fn backup_view(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut view = div()
            .id(BACKUP_VIEW_ID)
            .debug_selector(|| BACKUP_VIEW_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(12.0))
            .children(self.confirmation_card(cx));
        view = view.child(self.automatic_card(cx));
        view.child(self.export_card(cx))
    }

    fn automatic_card(&mut self, cx: &mut Context<Self>) -> Div {
        let title = self.text(cx, keys::DATA_MIGRATION_AUTOMATIC_TITLE);
        let description = self.text(cx, keys::DATA_MIGRATION_AUTOMATIC_DESCRIPTION);
        let mut card = card(self.theme)
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(card_heading(self.theme, title, description));
        let Some(automatic) = &self.automatic else {
            return card.child(loading_text(self.theme));
        };
        let retention = self
            .inputs
            .as_ref()
            .map(|inputs| inputs.automatic_retention.clone());
        let frequency = automatic.frequency.clone();
        let directory = automatic.directory.clone();
        let frequency_labels = [
            ("off", self.text(cx, keys::DATA_MIGRATION_FREQUENCY_OFF)),
            ("daily", self.text(cx, keys::DATA_MIGRATION_FREQUENCY_DAILY)),
            (
                "weekly",
                self.text(cx, keys::DATA_MIGRATION_FREQUENCY_WEEKLY),
            ),
        ];
        let mut fields = div()
            .grid()
            .grid_cols(2)
            .gap(px(12.0))
            .child(field(
                self.theme,
                self.text(cx, keys::DATA_MIGRATION_AUTOMATIC_FREQUENCY),
                frequency_chips(
                    self.theme,
                    &frequency,
                    frequency_labels,
                    cx,
                    |this, value, cx| this.set_automatic_frequency(value, cx),
                ),
            ))
            .child(field(
                self.theme,
                self.text(cx, keys::DATA_MIGRATION_RETENTION_COUNT),
                retention
                    .as_ref()
                    .map(|input_state| text_input(self.theme, input_state, false))
                    .unwrap_or_else(|| div().into_any_element()),
            ));
        fields = fields.child(
            div()
                .col_span(2)
                .flex()
                .items_end()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .gap(px(6.0))
                        .child(label(
                            self.theme,
                            self.text(cx, keys::DATA_MIGRATION_BACKUP_DIRECTORY),
                        ))
                        .child(read_only_path(
                            self.theme,
                            if directory.is_empty() {
                                self.text(cx, keys::DATA_MIGRATION_DEFAULT_BACKUP_DIRECTORY)
                            } else {
                                directory
                            },
                        )),
                )
                .child(action_button(
                    self.theme,
                    "settings-data-migration-choose-directory",
                    self.text(cx, keys::DATA_MIGRATION_CHOOSE_DIRECTORY),
                    Variant::Outline,
                    false,
                    cx,
                    |this, window, cx| this.choose_automatic_directory(window, cx),
                )),
        );
        card = card.child(fields);
        let mut categories = div().grid().grid_cols(2).gap(px(6.0));
        for category in BackupCategory::ALL
            .into_iter()
            .filter(|category| *category != BackupCategory::Secrets)
        {
            categories = categories.child(self.automatic_category_row(category, cx));
        }
        card.child(categories)
            .child(hint(
                self.theme,
                self.text(cx, keys::DATA_MIGRATION_AUTOMATIC_SECRETS_EXCLUDED),
            ))
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(action_button(
                        self.theme,
                        AUTO_SAVE_BUTTON_ID,
                        self.text(cx, keys::DATA_MIGRATION_AUTOMATIC_TITLE),
                        Variant::Default,
                        self.busy.is_some(),
                        cx,
                        |this, window, cx| this.save_automatic(window, cx),
                    ))
                    .child(action_button(
                        self.theme,
                        BACKUP_NOW_BUTTON_ID,
                        self.text(cx, keys::DATA_MIGRATION_BACKUP_NOW),
                        Variant::Outline,
                        self.busy.is_some(),
                        cx,
                        |this, window, cx| this.backup_now(window, cx),
                    )),
            )
    }

    fn automatic_category_row(
        &mut self,
        category: BackupCategory,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let checked = self
            .automatic
            .as_ref()
            .is_some_and(|settings| category.value(&settings.selection));
        let label = self.text(cx, category.label_key());
        category_chip(
            self.theme,
            format!("settings-data-migration-auto-{:?}", category),
            label,
            checked,
            self.busy.is_some(),
            cx,
            move |this, _, cx| this.toggle_automatic_category(category, cx),
        )
    }

    fn export_card(&mut self, cx: &mut Context<Self>) -> Div {
        let title = self.text(cx, keys::DATA_MIGRATION_EXPORT_TITLE);
        let description = self.text(cx, keys::DATA_MIGRATION_EXPORT_DESCRIPTION);
        let mut categories = div().grid().grid_cols(2).gap(px(6.0));
        for category in BackupCategory::ALL {
            categories = categories.child(self.export_category_row(category, cx));
        }
        let mut card = card(self.theme)
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(card_heading(self.theme, title, description))
            .child(categories);
        if self.selection.secrets {
            card = card.child(hint(
                self.theme,
                self.text(cx, keys::DATA_MIGRATION_ENCRYPTED_SECRETS_DESC),
            ));
        }
        if self.selection.secrets || self.password_entered(cx) {
            card = card.child(self.export_passwords(cx));
        }
        card.child(action_button(
            self.theme,
            EXPORT_BUTTON_ID,
            self.text(cx, keys::DATA_MIGRATION_EXPORT_ACTION),
            Variant::Default,
            self.busy.is_some() || !self.selection_any(),
            cx,
            |this, window, cx| this.choose_export_path(window, cx),
        ))
        .children(self.export_result.as_ref().map(|result| {
            hint(
                self.theme,
                format!(
                    "{} — {}",
                    result.output_path,
                    format_size(result.output_path.len() as u64)
                ),
            )
        }))
    }

    fn password_entered(&self, cx: &App) -> bool {
        self.inputs.as_ref().is_some_and(|inputs| {
            !inputs.export_password.read(cx).value().is_empty()
                || !inputs.confirm_password.read(cx).value().is_empty()
        })
    }

    fn export_passwords(&mut self, cx: &mut Context<Self>) -> Div {
        let inputs = self.inputs.as_ref().map(|inputs| {
            (
                inputs.export_password.clone(),
                inputs.confirm_password.clone(),
            )
        });
        let mut row = div().grid().grid_cols(2).gap(px(8.0));
        if let Some((password, confirmation)) = inputs {
            row = row
                .child(field(
                    self.theme,
                    self.text(cx, keys::DATA_MIGRATION_BACKUP_PASSWORD),
                    text_input(self.theme, &password, self.busy.is_some()),
                ))
                .child(field(
                    self.theme,
                    self.text(cx, keys::DATA_MIGRATION_CONFIRM_PASSWORD),
                    text_input(self.theme, &confirmation, self.busy.is_some()),
                ));
        }
        row
    }

    fn export_category_row(
        &mut self,
        category: BackupCategory,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let checked = category.value(&self.selection);
        let label = self.text(cx, category.label_key());
        category_chip(
            self.theme,
            format!("settings-data-migration-export-{:?}", category),
            label,
            checked,
            self.busy.is_some(),
            cx,
            move |this, _, cx| this.toggle_category(category, cx),
        )
    }
}
