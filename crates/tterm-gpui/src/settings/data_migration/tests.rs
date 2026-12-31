use tterm_core::backup::BackupSelection;

use super::{BackupCategory, SyncCategory};

fn selection() -> BackupSelection {
    BackupSelection {
        settings: true,
        profiles: true,
        session: true,
        known_hosts: true,
        sftp_directories: true,
        command_library: true,
        themes: true,
        logs: false,
        secrets: false,
    }
}

#[test]
fn backup_categories_read_and_write_their_shared_selection_fields() {
    let mut selection = selection();
    assert!(BackupCategory::Settings.value(&selection));
    assert!(BackupCategory::Commands.value(&selection));
    assert!(!BackupCategory::Secrets.value(&selection));

    BackupCategory::Settings.set(&mut selection, false);
    BackupCategory::Secrets.set(&mut selection, true);

    assert!(!selection.settings);
    assert!(selection.secrets);
}

#[test]
fn every_sync_category_has_a_distinct_sidebar_label() {
    let labels = SyncCategory::ALL
        .into_iter()
        .map(|category| category.label_key().as_str())
        .collect::<std::collections::HashSet<_>>();

    assert_eq!(labels.len(), SyncCategory::ALL.len());
}

#[test]
fn webdav_selection_keeps_passwords_with_profiles() {
    let mut selection = selection();
    selection.secrets = false;

    BackupCategory::Secrets.set_with_dependencies(&mut selection, true);
    assert!(selection.secrets);
    assert!(
        selection.profiles,
        "passwords need their connection profiles"
    );

    BackupCategory::Profiles.set_with_dependencies(&mut selection, false);
    assert!(!selection.profiles);
    assert!(
        !selection.secrets,
        "removing profiles removes their passwords"
    );
}

fn remote_entry(file_name: &str) -> tterm_core::backup::remote::RemoteBackupEntry {
    tterm_core::backup::remote::RemoteBackupEntry {
        file_name: file_name.to_string(),
        size_bytes: 1,
        created_at: None,
        device: None,
        current_device: false,
    }
}

#[test]
fn refreshing_remote_backups_prunes_checked_files_that_are_gone() {
    let mut selected = std::collections::HashSet::from([
        "keep.tterm-backup".to_string(),
        "gone.tterm-backup".to_string(),
    ]);

    super::remote_selection::retain_available(&mut selected, ["keep.tterm-backup"]);

    assert_eq!(
        selected,
        std::collections::HashSet::from(["keep.tterm-backup".to_string()])
    );
}

#[test]
fn a_partial_remote_delete_keeps_failed_files_checked_and_returns_the_error() {
    let mut entries = vec![
        remote_entry("one.tterm-backup"),
        remote_entry("two.tterm-backup"),
        remote_entry("three.tterm-backup"),
    ];
    let mut selected = std::collections::HashSet::from([
        "one.tterm-backup".to_string(),
        "two.tterm-backup".to_string(),
        "three.tterm-backup".to_string(),
    ]);
    let result = tterm_core::backup::remote::WebDavDeleteResult {
        deleted: vec![
            "one.tterm-backup".to_string(),
            "three.tterm-backup".to_string(),
        ],
        error: Some("two could not be deleted".to_string()),
    };

    let error = super::remote_selection::apply_delete_result(&mut entries, &mut selected, result);

    assert_eq!(error.as_deref(), Some("two could not be deleted"));
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.file_name.as_str())
            .collect::<Vec<_>>(),
        ["two.tterm-backup"]
    );
    assert_eq!(
        selected,
        std::collections::HashSet::from(["two.tterm-backup".to_string()])
    );
}

#[test]
fn selecting_all_remote_backups_only_checks_the_listed_files() {
    let listed = ["one.tterm-backup", "two.tterm-backup"];
    let mut selected = std::collections::HashSet::from(["stale.tterm-backup".to_string()]);
    super::remote_selection::set_all(&mut selected, listed.map(str::to_string), true);

    assert_eq!(selected.len(), 2);
    assert!(!selected.contains("stale.tterm-backup"));
    assert!(super::remote_selection::all_selected(&selected, listed));
    assert!(!super::remote_selection::all_selected(
        &selected,
        ["one.tterm-backup", "two.tterm-backup", "three.tterm-backup",],
    ));
}

#[test]
fn a_checked_set_with_other_names_never_reports_all_selected() {
    let listed = ["one.tterm-backup", "two.tterm-backup"];
    let same_count = std::collections::HashSet::from([
        "one.tterm-backup".to_string(),
        "gone.tterm-backup".to_string(),
    ]);

    assert_eq!(same_count.len(), listed.len());
    assert!(
        !super::remote_selection::all_selected(&same_count, listed),
        "the same number of checked names must not select all"
    );
    assert!(
        !super::remote_selection::all_selected(&std::collections::HashSet::new(), [""; 0]),
        "an empty listing is never all selected"
    );
}

mod confirmation_modal {
    use gpui_kit::div;
    use gpui_kit::prelude::*;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        Entity, IntoElement, MouseButton, Render, TestAppContext, VisualTestContext, Window,
    };
    use tterm_core::i18n::language::Language;
    use tterm_ui::tokens::palette::DARK;

    use crate::app::runtime::{GpuiRuntime, test_runtime};
    use crate::locale::Locale;
    use crate::settings::data_migration::{
        BusyAction, CONFIRMATION_CLOSE_ID, CONFIRMATION_ID, DataMigrationSetting,
        PendingConfirmation,
    };

    struct Probe {
        setting: Entity<DataMigrationSetting>,
    }

    impl Probe {
        fn new(setting: Entity<DataMigrationSetting>, cx: &mut Context<Self>) -> Self {
            cx.observe(&setting, |_, _, cx| cx.notify()).detach();
            Self { setting }
        }
    }

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .relative()
                .size_full()
                .child(
                    self.setting
                        .update(cx, |setting, cx| setting.render(Default::default(), cx)),
                )
                .children(self.setting.update(cx, |setting, cx| setting.dialog(cx)))
        }
    }

    #[gpui_kit::test]
    fn sync_applied_hook_runs_with_the_changed_categories(cx: &mut TestAppContext) {
        use std::cell::RefCell;
        use std::rc::Rc;

        let (_runtime, setting) = setup(cx);
        let seen = Rc::new(RefCell::new(Vec::<String>::new()));
        let recorded = seen.clone();
        cx.update(|cx| {
            setting.update(cx, |setting, _| {
                setting.on_sync_applied = Some(Rc::new(move |changed, _, _| {
                    recorded.borrow_mut().extend(changed);
                }));
            });
        });
        let visual = show(cx, setting.clone());
        visual.update(|window, cx| {
            crate::settings::data_migration::actions::sync::deliver_sync_applied(
                &setting.downgrade(),
                None,
                &["collapsedTabsPinned".to_string()],
                window,
                cx,
            );
        });
        assert_eq!(*seen.borrow(), ["collapsedTabsPinned".to_string()]);
    }

    #[gpui_kit::test]
    fn sync_applied_hook_runs_after_the_settings_page_closed(cx: &mut TestAppContext) {
        use std::cell::RefCell;
        use std::rc::Rc;

        let (_runtime, setting) = setup(cx);
        let seen = Rc::new(RefCell::new(Vec::<String>::new()));
        let recorded = seen.clone();
        cx.update(|cx| {
            setting.update(cx, |setting, _| {
                setting.on_sync_applied = Some(Rc::new(move |changed, _, _| {
                    recorded.borrow_mut().extend(changed);
                }));
            });
        });
        let visual = show(cx, setting.clone());
        visual.update(|window, cx| {
            setting.update(cx, |setting, cx| {
                setting.close_page(window, cx);
            });
            let weak = setting.downgrade();
            crate::settings::data_migration::actions::sync::deliver_sync_applied(
                &weak,
                None,
                &["collapsedTabsPinned".to_string()],
                window,
                cx,
            );
        });
        assert_eq!(*seen.borrow(), ["collapsedTabsPinned".to_string()]);
    }

    fn setup(cx: &mut TestAppContext) -> (GpuiRuntime, Entity<DataMigrationSetting>) {
        cx.update(gpui_kit::init);
        cx.executor().allow_parking();
        let runtime = test_runtime();
        let locale = cx.new(|_| Locale::new(Language::En));
        let setting =
            cx.new(|cx| DataMigrationSetting::new(runtime.services.clone(), locale, DARK, cx));
        (runtime, setting)
    }

    fn show(
        cx: &mut TestAppContext,
        setting: Entity<DataMigrationSetting>,
    ) -> &mut VisualTestContext {
        let (_, visual) = cx.add_window_view(move |window, cx| {
            let probe = cx.new(|cx| Probe::new(setting.clone(), cx));
            gpui_kit::base::Root::new(probe, window, cx)
        });
        visual.simulate_resize(gpui_kit::size(gpui_kit::px(1000.0), gpui_kit::px(900.0)));
        visual
    }

    fn set_confirmation(
        visual: &mut VisualTestContext,
        setting: &Entity<DataMigrationSetting>,
        confirmation: Option<PendingConfirmation>,
    ) {
        visual.update(|_, cx| {
            setting.update(cx, |setting, cx| {
                setting.confirmation = confirmation;
                cx.notify();
            });
        });
        visual.update(|window, cx| window.render_frame(cx));
    }

    fn click(visual: &mut VisualTestContext, id: &str) {
        let id: &'static str = Box::leak(id.to_string().into_boxed_str());
        visual.update(|window, cx| window.render_frame(cx));
        let bounds = visual
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("{id} should be laid out"));
        let center = bounds.center();
        visual.simulate_mouse_down(center, MouseButton::Left, Default::default());
        visual.simulate_mouse_up(center, MouseButton::Left, Default::default());
        visual.update(|window, cx| window.render_frame(cx));
    }

    fn press(visual: &mut VisualTestContext, chord: &str) {
        visual.update(|window, cx| window.render_frame(cx));
        visual.simulate_keystrokes(chord);
        visual.update(|window, cx| window.render_frame(cx));
    }

    #[gpui_kit::test]
    fn confirmation_modal_opens_and_cancels_from_its_controls_and_escape(cx: &mut TestAppContext) {
        let (_runtime, setting) = setup(cx);
        let visual = show(cx, setting.clone());
        visual.update(|window, cx| window.render_frame(cx));
        assert!(visual.debug_bounds(CONFIRMATION_ID).is_none());

        set_confirmation(visual, &setting, Some(PendingConfirmation::Import));
        assert!(visual.debug_bounds(CONFIRMATION_ID).is_some());
        assert!(
            visual
                .debug_bounds("settings-data-migration-confirm-cancel")
                .is_some()
        );
        assert!(
            visual
                .debug_bounds("settings-data-migration-confirm-ok")
                .is_some()
        );
        assert!(visual.debug_bounds(CONFIRMATION_CLOSE_ID).is_some());

        click(visual, "settings-data-migration-confirm-cancel");
        assert!(visual.update(|_, cx| setting.read(cx).confirmation.is_none()));
        assert!(visual.debug_bounds(CONFIRMATION_ID).is_none());

        set_confirmation(visual, &setting, Some(PendingConfirmation::ClearWebDav));
        click(visual, CONFIRMATION_CLOSE_ID);
        assert!(visual.update(|_, cx| setting.read(cx).confirmation.is_none()));
        assert!(visual.debug_bounds(CONFIRMATION_ID).is_none());

        set_confirmation(visual, &setting, Some(PendingConfirmation::ResetSync));
        press(visual, "escape");
        assert!(visual.update(|_, cx| setting.read(cx).confirmation.is_none()));
        assert!(visual.debug_bounds(CONFIRMATION_ID).is_none());
    }

    #[gpui_kit::test]
    fn confirmation_modal_confirms_from_the_ok_button_and_enter(cx: &mut TestAppContext) {
        let (_runtime, setting) = setup(cx);
        let visual = show(cx, setting.clone());

        set_confirmation(visual, &setting, Some(PendingConfirmation::Import));
        click(visual, "settings-data-migration-confirm-ok");
        assert!(visual.update(|_, cx| setting.read(cx).confirmation.is_none()));
        assert!(visual.debug_bounds(CONFIRMATION_ID).is_none());

        set_confirmation(visual, &setting, Some(PendingConfirmation::Import));
        press(visual, "enter");
        assert!(visual.update(|_, cx| setting.read(cx).confirmation.is_none()));
        assert!(visual.debug_bounds(CONFIRMATION_ID).is_none());
    }

    #[gpui_kit::test]
    fn a_busy_confirmation_ignores_escape_enter_and_the_controls(cx: &mut TestAppContext) {
        let (_runtime, setting) = setup(cx);
        let visual = show(cx, setting.clone());
        set_confirmation(visual, &setting, Some(PendingConfirmation::Import));
        visual.update(|_, cx| {
            setting.update(cx, |setting, cx| {
                setting.busy = Some(BusyAction::ListWebDav);
                cx.notify();
            });
        });
        visual.update(|window, cx| window.render_frame(cx));

        press(visual, "escape");
        assert!(visual.update(|_, cx| setting.read(cx).confirmation.is_some()));
        press(visual, "enter");
        assert!(visual.update(|_, cx| setting.read(cx).confirmation.is_some()));
        click(visual, CONFIRMATION_CLOSE_ID);
        assert!(visual.update(|_, cx| setting.read(cx).confirmation.is_some()));
        click(visual, "settings-data-migration-confirm-cancel");
        assert!(visual.update(|_, cx| setting.read(cx).confirmation.is_some()));
    }
}
