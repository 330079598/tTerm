use super::super::BusyAction;
use super::common::*;
use super::*;

impl DataMigrationSetting {
    pub(super) fn import_view(
        &mut self,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let title = self.text(cx, keys::DATA_MIGRATION_IMPORT_TITLE);
        let description = self.text(cx, keys::DATA_MIGRATION_IMPORT_DESCRIPTION);
        let choose_label = if self.busy == Some(BusyAction::Inspect) {
            self.text(cx, keys::DATA_MIGRATION_INSPECTING)
        } else {
            self.text(cx, keys::DATA_MIGRATION_CHOOSE_BACKUP)
        };
        let mut card = card(self.theme)
            .id(IMPORT_VIEW_ID)
            .debug_selector(|| IMPORT_VIEW_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(card_heading(self.theme, title, description))
            .child(action_button(
                self.theme,
                "settings-data-migration-choose-import",
                choose_label,
                Variant::Outline,
                self.busy.is_some(),
                cx,
                |this, window, cx| this.choose_import_file(window, cx),
            ));
        if !self.import_path.is_empty() {
            card = card.child(hint(self.theme, self.import_path.clone()));
        }
        if let Some(source) = &self.import_source {
            card = card.child(hint(
                self.theme,
                format!(
                    "{} · {}",
                    self.text(cx, keys::DATA_MIGRATION_WEBDAV_IMPORT_SOURCE),
                    source.file_name
                ),
            ));
        }
        if let Some(result) = &self.inspect_result {
            card = card.child(self.inspect_summary(cx, result));
            if let Some(warning) = self.account_change_warning(cx) {
                card = card.child(hint(self.theme, warning));
            }
            if result.requires_password && !result.password_verified {
                let password = self
                    .inputs
                    .as_ref()
                    .map(|inputs| inputs.import_password.clone());
                if let Some(password) = password {
                    let verify_label = if self.busy == Some(BusyAction::Verify) {
                        self.text(cx, keys::DATA_MIGRATION_VERIFYING)
                    } else {
                        self.text(cx, keys::DATA_MIGRATION_VERIFY)
                    };
                    card = card.child(
                        div()
                            .flex()
                            .items_end()
                            .gap(px(8.0))
                            .child(div().flex_1().child(field(
                                self.theme,
                                self.text(cx, keys::DATA_MIGRATION_BACKUP_PASSWORD),
                                text_input(self.theme, &password, self.busy.is_some()),
                            )))
                            .child(action_button(
                                self.theme,
                                "settings-data-migration-verify",
                                verify_label,
                                Variant::Outline,
                                self.busy.is_some(),
                                cx,
                                |this, window, cx| this.verify_import_password(window, cx),
                            )),
                    );
                }
            }
        }
        card = card.child(self.import_categories(cx));
        card = card.child(self.conflict_strategy_row(typography, cx));
        let import_label = if self.busy == Some(BusyAction::Import) {
            self.text(cx, keys::DATA_MIGRATION_IMPORTING)
        } else {
            self.text(cx, keys::DATA_MIGRATION_IMPORT_ACTION)
        };
        card = card.child(action_button(
            self.theme,
            IMPORT_BUTTON_ID,
            import_label,
            Variant::Default,
            self.busy.is_some() || self.inspect_result.is_none() || !self.selection_any(),
            cx,
            |this, window, cx| this.request_import(window, cx),
        ));
        self.import_outcome(card, cx)
    }

    fn import_outcome(&self, mut card: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        if let Some(result) = &self.import_result {
            let arguments = [
                (
                    "profiles",
                    ArgumentValue::Number(result.profiles_imported as f64),
                ),
                (
                    "commands",
                    ArgumentValue::Number(result.commands_imported as f64),
                ),
                (
                    "secrets",
                    ArgumentValue::Number(result.secrets_imported as f64),
                ),
            ];
            let summary = self.translated(cx, keys::DATA_MIGRATION_IMPORT_SUMMARY, &arguments);
            card = card.child(hint(self.theme, summary));
            if !result.pre_import_backup_path.is_empty() {
                card = card.child(hint(
                    self.theme,
                    format!(
                        "{} · {}",
                        self.text(cx, keys::DATA_MIGRATION_HISTORY_TITLE),
                        result.pre_import_backup_path
                    ),
                ));
            }
            if result.requires_restart {
                card = card.child(hint(
                    self.theme,
                    self.text(cx, keys::SETTINGS_RESTART_TO_APPLY),
                ));
                card = card.child(action_button(
                    self.theme,
                    "settings-data-migration-restart",
                    self.text(cx, keys::DATA_MIGRATION_RESTART_NOW),
                    Variant::Default,
                    self.busy.is_some() || self.request_restart.is_none(),
                    cx,
                    |this, _, cx| {
                        if let Some(restart) = &this.request_restart {
                            restart(cx);
                        }
                    },
                ));
            }
            if !result.missing_key_files.is_empty() {
                card = card
                    .child(hint(
                        self.theme,
                        self.text(cx, keys::DATA_MIGRATION_MISSING_KEY_FILES),
                    ))
                    .child(hint(
                        self.theme,
                        self.text(cx, keys::DATA_MIGRATION_MISSING_KEY_FILES_DESC),
                    ));
            }
            for key_file in &result.missing_key_files {
                card = card.child(hint(
                    self.theme,
                    format!("{} · {}", key_file.path, key_file.profiles.join(", ")),
                ));
            }
        }
        card
    }

    pub(in crate::settings::data_migration) fn account_change_warning(
        &self,
        cx: &App,
    ) -> Option<String> {
        if !self.selection.settings {
            return None;
        }
        let change = self.inspect_result.as_ref()?.diff.webdav_account.as_ref()?;
        let from = change
            .from
            .clone()
            .unwrap_or_else(|| self.text(cx, keys::DATA_MIGRATION_WEBDAV_ACCOUNT_NONE));
        Some(format!(
            "{}\n{} → {}\n{}",
            self.text(cx, keys::DATA_MIGRATION_WEBDAV_ACCOUNT_TITLE),
            from,
            change.to,
            self.text(cx, keys::DATA_MIGRATION_WEBDAV_ACCOUNT_DESCRIPTION)
        ))
    }

    fn inspect_summary(
        &self,
        cx: &mut Context<Self>,
        result: &tterm_core::backup::BackupInspectResult,
    ) -> Div {
        let arguments = [
            (
                "added",
                ArgumentValue::Number(result.diff.profiles.added as f64),
            ),
            (
                "updated",
                ArgumentValue::Number(result.diff.profiles.updated as f64),
            ),
        ];
        let mut profile_changes =
            self.translated(cx, keys::DATA_MIGRATION_PROFILE_CHANGES, &arguments);
        let changes = &result.diff.commands;
        let commands = self.translated(
            cx,
            keys::DATA_MIGRATION_COMMAND_CHANGES,
            &[
                ("added", ArgumentValue::Number(changes.added as f64)),
                ("updated", ArgumentValue::Number(changes.updated as f64)),
            ],
        );
        profile_changes.push_str(&format!(" · {commands}"));
        if self.selection.settings && result.diff.settings_changed {
            profile_changes.push_str(" · ");
            profile_changes.push_str(&self.text(cx, keys::DATA_MIGRATION_SETTINGS_WILL_CHANGE));
        }
        hint(
            self.theme,
            format!(
                "{} · {} · {}: {} · {}: {}",
                result.manifest.app_version(),
                result.manifest.created_at(),
                self.text(cx, keys::DATA_MIGRATION_PROFILE_COUNT),
                result.profile_count,
                self.text(cx, keys::DATA_MIGRATION_SECRET_COUNT),
                result.secret_count,
            ) + " · "
                + &profile_changes,
        )
    }

    fn import_categories(&mut self, cx: &mut Context<Self>) -> Div {
        let mut grid = div().grid().grid_cols(2).gap(px(6.0));
        let available = self
            .inspect_result
            .as_ref()
            .map(|result| result.manifest.selection().clone())
            .unwrap_or_default();
        for category in BackupCategory::ALL {
            let checked = category.value(&self.selection);
            let enabled = category.value(&available);
            let label = self.text(cx, category.label_key());
            grid = grid.child(category_chip(
                self.theme,
                format!("settings-data-migration-import-{:?}", category),
                label,
                checked,
                !enabled || self.busy.is_some(),
                cx,
                move |this, _, cx| this.toggle_category(category, cx),
            ));
        }
        grid
    }

    fn conflict_strategy_row(&mut self, typography: UiTypography, cx: &mut Context<Self>) -> Div {
        let mut row =
            SegmentedControl::compact("settings-data-migration-conflict", self.theme, typography);
        for (value, key) in [
            ("merge", keys::DATA_MIGRATION_MERGE),
            ("replace", keys::DATA_MIGRATION_REPLACE),
        ] {
            let segment = Segment::new(
                format!("settings-data-migration-conflict-{value}"),
                self.text(cx, key),
                self.conflict_strategy == value,
            )
            .disabled(self.busy.is_some());
            row = row.option(
                segment,
                cx.listener(move |this, _, _, cx| this.set_conflict_strategy(value, cx)),
            );
        }
        field(
            self.theme,
            self.text(cx, keys::DATA_MIGRATION_CONFLICT_STRATEGY),
            row.into_any_element(),
        )
    }
}
