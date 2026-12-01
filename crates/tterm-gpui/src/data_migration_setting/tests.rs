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
