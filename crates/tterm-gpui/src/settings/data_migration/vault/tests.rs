use super::*;

fn status(
    storage_mode: &str,
    unlocked: bool,
    has_master_password: bool,
    migration_pending: bool,
) -> SecretBackendStatus {
    SecretBackendStatus {
        storage_mode: storage_mode.to_string(),
        keyring_available: storage_mode == "system",
        unlocked,
        has_master_password,
        persistence_available: unlocked && storage_mode != MEMORY_STORAGE_MODE,
        migration_pending,
        verification_method: "none".to_string(),
        message: None,
    }
}

fn locked_status() -> SecretBackendStatus {
    status("password", false, true, false)
}

fn unlocked_status() -> SecretBackendStatus {
    status("password", true, true, false)
}

fn state_with(status: SecretBackendStatus) -> VaultUiState {
    let mut state = VaultUiState::default();
    state.apply_status(status);
    state
}

#[test]
fn a_locked_password_vault_can_be_unlocked_in_place() {
    let mut state = state_with(locked_status());

    assert_eq!(
        state.status().map(|status| status.storage_mode.as_str()),
        Some("password")
    );
    assert!(state.is_locked());
    assert!(!state.is_unlocked());
    assert!(state.can_unlock());
    assert!(!state.needs_settings_hint());
    assert!(!state.prompt_visible(), "loading a status is passive");

    assert!(state.start_unlock(None));
    assert!(state.prompt_visible());
}

#[test]
fn memory_mode_is_not_locked_and_cannot_open_the_prompt() {
    let mut state = state_with(status("memory", false, true, true));

    assert!(!state.is_locked());
    assert!(!state.can_unlock());
    assert!(state.needs_settings_hint());
    assert!(!state.start_unlock(Some(VaultRetry::Sync)));
    assert!(!state.prompt_visible());
}

#[test]
fn a_master_password_or_a_pending_migration_allows_unlocking() {
    let recovery = state_with(status("system", false, true, false));
    assert!(recovery.can_unlock());
    assert!(!recovery.needs_settings_hint());

    let migration = state_with(status("system", false, false, true));
    assert!(migration.can_unlock());
    assert!(!migration.needs_settings_hint());

    let nothing = state_with(status("system", false, false, false));
    assert!(!nothing.can_unlock());
    assert!(nothing.needs_settings_hint());
    let mut nothing = nothing;
    assert!(!nothing.start_unlock(None));
}

#[test]
fn other_errors_are_not_locked_errors() {
    for error in [
        "",
        "Incorrect master password.",
        "Saved passwords are locked.",
        "The system credential store is unavailable.",
    ] {
        assert!(!is_vault_locked_error(error), "{error}");
    }
    assert!(is_vault_locked_error(VAULT_LOCKED));
    assert!(is_vault_locked_error(&format!(
        "Migration failed: {VAULT_LOCKED} Try again."
    )));

    let mut state = state_with(locked_status());
    assert!(!state.observe_locked_error("Incorrect master password.", Some(VaultRetry::Sync)));
    assert!(!state.prompt_visible());
    assert!(!state.busy());
    assert!(state.error().is_none());
    assert!(state.retry_target().is_none());
}

#[test]
fn a_passive_locked_observation_never_opens_the_prompt() {
    let mut state = state_with(locked_status());

    assert!(state.observe_locked_error(VAULT_LOCKED, Some(VaultRetry::ListRemoteBackups)));
    assert!(!state.prompt_visible());
    assert!(!state.busy());
    assert!(state.error().is_none());
    assert_eq!(state.retry_target(), Some(&VaultRetry::ListRemoteBackups));

    // A fresh locked status is also passive.
    state.apply_status(locked_status());
    assert!(!state.prompt_visible());
    assert_eq!(state.retry_target(), Some(&VaultRetry::ListRemoteBackups));
}

#[test]
fn cancelling_closes_the_prompt_and_discards_the_retry() {
    let mut state = state_with(locked_status());
    assert!(state.start_unlock(Some(VaultRetry::Sync)));
    let attempt = state.submit_unlock().expect("submit");
    assert!(state.busy());

    state.cancel_unlock();

    assert!(!state.prompt_visible());
    assert!(!state.busy());
    assert!(state.error().is_none());
    assert!(state.retry_target().is_none());
    assert!(
        state
            .finish_unlock(attempt, Ok(unlocked_status()))
            .is_none()
    );
    assert!(state.is_locked(), "the cancelled completion was ignored");
}

#[test]
fn an_older_completion_cannot_change_the_current_attempt() {
    let mut state = state_with(locked_status());
    assert!(state.start_unlock(Some(VaultRetry::Sync)));
    let first = state.submit_unlock().expect("first submit");

    state.cancel_unlock();
    assert!(state.start_unlock(Some(VaultRetry::Sync)));
    let second = state.submit_unlock().expect("second submit");

    assert!(state.finish_unlock(first, Ok(unlocked_status())).is_none());
    assert!(state.is_locked());
    assert!(state.busy(), "the second attempt is still running");

    assert_eq!(
        state.finish_unlock(second, Ok(unlocked_status())),
        Some(VaultRetry::Sync)
    );
    assert!(!state.busy());
    assert!(!state.prompt_visible());
    assert!(state.is_unlocked());
}

#[test]
fn a_failed_unlock_keeps_the_prompt_and_the_retry() {
    let mut state = state_with(locked_status());
    let save = VaultRetry::SaveRemoteBackup {
        file_name: "backup.zip".to_string(),
        output_path: PathBuf::from("/tmp/backup.zip"),
    };
    assert!(state.start_unlock(Some(save.clone())));
    let attempt = state.submit_unlock().expect("submit");

    assert!(
        state
            .finish_unlock(attempt, Err("Incorrect master password.".to_string()))
            .is_none()
    );

    assert!(!state.busy());
    assert!(state.prompt_visible());
    assert_eq!(state.error(), Some("Incorrect master password."));
    assert_eq!(state.retry_target(), Some(&save));
}

#[test]
fn a_status_unlocked_elsewhere_releases_the_retry_without_a_prompt() {
    let mut state = state_with(locked_status());
    assert!(state.start_unlock(Some(VaultRetry::Sync)));

    assert_eq!(
        state.apply_status(unlocked_status()),
        Some(VaultRetry::Sync)
    );

    assert!(!state.prompt_visible());
    assert!(!state.busy());
    assert!(state.error().is_none());
    assert!(state.retry_target().is_none());
}

#[test]
fn remote_retries_keep_the_exact_user_operation() {
    let restore = VaultRetry::RestoreRemoteBackup {
        file_name: "backup.zip".to_string(),
    };
    let other_restore = VaultRetry::RestoreRemoteBackup {
        file_name: "other.zip".to_string(),
    };
    let save = VaultRetry::SaveRemoteBackup {
        file_name: "backup.zip".to_string(),
        output_path: PathBuf::from("/tmp/backup.zip"),
    };
    let other_save = VaultRetry::SaveRemoteBackup {
        file_name: "backup.zip".to_string(),
        output_path: PathBuf::from("/tmp/other.zip"),
    };
    let delete_one = VaultRetry::DeleteRemoteBackups {
        file_names: vec!["backup.zip".to_string()],
    };

    assert_ne!(restore, other_restore);
    assert_ne!(restore, save, "restoring and saving are separate actions");
    assert_ne!(
        save, other_save,
        "a retry must save to the path the user picked, not reopen the picker"
    );
    assert_ne!(restore, delete_one);
    assert_ne!(VaultRetry::ListRemoteBackups, VaultRetry::Sync);
}

#[test]
fn a_delete_batch_retry_keeps_every_file_in_selection_order() {
    let mut state = state_with(locked_status());
    let batch = VaultRetry::DeleteRemoteBackups {
        file_names: vec![
            "second.zip".to_string(),
            "first.zip".to_string(),
            "third.zip".to_string(),
        ],
    };
    let reordered = VaultRetry::DeleteRemoteBackups {
        file_names: vec![
            "first.zip".to_string(),
            "second.zip".to_string(),
            "third.zip".to_string(),
        ],
    };
    let single = VaultRetry::DeleteRemoteBackups {
        file_names: vec!["second.zip".to_string()],
    };

    assert_ne!(batch, reordered, "the batch order is part of the action");
    assert_ne!(
        batch, single,
        "retrying one row must not delete only part of the batch"
    );

    assert!(state.start_unlock(Some(batch.clone())));
    assert_eq!(state.retry_target(), Some(&batch));

    // No new target keeps the batch a passive load retained.
    assert!(state.start_unlock(None));
    assert_eq!(state.retry_target(), Some(&batch));

    let attempt = state.submit_unlock().expect("submit");
    let Some(VaultRetry::DeleteRemoteBackups { file_names }) =
        state.finish_unlock(attempt, Ok(unlocked_status()))
    else {
        panic!("the unlock must rerun the batch delete");
    };
    assert_eq!(
        file_names,
        vec![
            "second.zip".to_string(),
            "first.zip".to_string(),
            "third.zip".to_string()
        ]
    );
    assert!(state.take_retry().is_none());
}

#[test]
fn a_remote_retry_is_consumed_once_by_a_successful_unlock() {
    let mut state = state_with(locked_status());
    let restore = VaultRetry::RestoreRemoteBackup {
        file_name: "one.zip".to_string(),
    };

    assert!(state.start_unlock(Some(restore.clone())));
    let attempt = state.submit_unlock().expect("submit");
    assert_eq!(
        state.finish_unlock(attempt, Ok(unlocked_status())),
        Some(restore)
    );

    assert!(state.retry_target().is_none());
    assert_eq!(state.take_retry(), None);

    // An observation without its own target cannot resurrect the old one.
    assert!(state.observe_locked_error(VAULT_LOCKED, None));
    assert!(state.retry_target().is_none());

    let save = VaultRetry::SaveRemoteBackup {
        file_name: "one.zip".to_string(),
        output_path: PathBuf::from("/tmp/one.zip"),
    };
    assert!(state.retain_retry(Some(save.clone())));
    assert!(!state.retain_retry(None));
    assert_eq!(state.take_retry(), Some(save));
    assert_eq!(state.take_retry(), None);
}

#[test]
fn submitting_needs_an_open_prompt() {
    let mut state = state_with(locked_status());

    assert!(state.begin_unlock().is_some());
    state.cancel_unlock();

    assert!(state.submit_unlock().is_none());
    assert!(!state.busy());

    assert!(state.start_unlock(None));
    assert!(state.submit_unlock().is_some());
    assert!(
        state.submit_unlock().is_none(),
        "a second submit must not replace the running attempt"
    );
}

#[test]
fn a_status_change_that_cannot_unlock_discards_the_prompt_and_retry() {
    let mut state = state_with(locked_status());
    assert!(state.start_unlock(Some(VaultRetry::Sync)));

    assert_eq!(
        state.apply_status(status("memory", false, true, true)),
        None
    );
    assert!(state.needs_settings_hint());
    assert!(!state.prompt_visible());
    assert!(!state.busy());
    assert!(state.retry_target().is_none());
}

#[test]
fn test_and_upload_webdav_are_distinct_retries_consumed_once() {
    assert_ne!(VaultRetry::TestWebDav, VaultRetry::UploadWebDav);
    assert_ne!(VaultRetry::TestWebDav, VaultRetry::Sync);
    assert_ne!(VaultRetry::UploadWebDav, VaultRetry::ListRemoteBackups);

    let mut state = state_with(locked_status());
    assert!(state.start_unlock(Some(VaultRetry::TestWebDav)));
    let attempt = state.submit_unlock().expect("submit");
    assert_eq!(
        state.finish_unlock(attempt, Ok(unlocked_status())),
        Some(VaultRetry::TestWebDav)
    );
    assert!(state.retry_target().is_none());
    assert_eq!(state.take_retry(), None);

    assert!(state.start_unlock(Some(VaultRetry::UploadWebDav)));
    let attempt = state.submit_unlock().expect("submit");
    assert_eq!(
        state.finish_unlock(attempt, Ok(unlocked_status())),
        Some(VaultRetry::UploadWebDav)
    );
    assert_eq!(state.take_retry(), None);
}

#[test]
fn a_real_locked_result_opens_the_unlock_path_after_an_unlocked_status() {
    let mut state = state_with(unlocked_status());
    assert!(state.is_unlocked());
    assert!(!state.is_locked());

    // An operation that finished after the status was read can still report
    // the lock; the cached status must not make that report disappear.
    assert!(state.observe_locked_error(VAULT_LOCKED, Some(VaultRetry::TestWebDav)));
    assert_eq!(state.retry_target(), Some(&VaultRetry::TestWebDav));
    assert!(!state.prompt_visible(), "observing stays passive");

    assert!(state.start_unlock(None));
    assert!(state.prompt_visible());
    let attempt = state.submit_unlock().expect("submit");
    assert_eq!(
        state.finish_unlock(attempt, Ok(unlocked_status())),
        Some(VaultRetry::TestWebDav)
    );
    assert!(state.take_retry().is_none());
}

#[test]
fn a_passive_remote_list_lock_keeps_its_retry_without_a_prompt() {
    let mut state = VaultUiState::default();

    assert!(state.observe_locked_error(VAULT_LOCKED, Some(VaultRetry::ListRemoteBackups)));

    assert_eq!(state.retry_target(), Some(&VaultRetry::ListRemoteBackups));
    assert!(!state.prompt_visible());
    assert!(!state.busy());
    assert!(state.error().is_none());
}

#[test]
fn a_locked_sync_retry_is_kept_and_consumed_once() {
    let mut state = state_with(locked_status());
    assert!(state.observe_locked_error(VAULT_LOCKED, Some(VaultRetry::Sync)));
    assert_eq!(state.retry_target(), Some(&VaultRetry::Sync));

    assert!(state.start_unlock(None));
    let attempt = state.submit_unlock().expect("submit");
    assert_eq!(
        state.finish_unlock(attempt, Ok(unlocked_status())),
        Some(VaultRetry::Sync)
    );
    assert!(state.take_retry().is_none());
}

#[test]
fn saving_a_remote_backup_keeps_the_chosen_output_path() {
    let output_path = PathBuf::from("/tmp/chosen/backup.zip");
    let save = VaultRetry::SaveRemoteBackup {
        file_name: "backup.tterm-backup".to_string(),
        output_path: output_path.clone(),
    };
    let mut state = state_with(locked_status());

    assert!(state.observe_locked_error(VAULT_LOCKED, Some(save.clone())));
    assert!(state.start_unlock(None));
    let attempt = state.submit_unlock().expect("submit");
    let Some(VaultRetry::SaveRemoteBackup {
        file_name,
        output_path: retried_path,
    }) = state.finish_unlock(attempt, Ok(unlocked_status()))
    else {
        panic!("the unlock must save the backup it was waiting for");
    };

    assert_eq!(file_name, "backup.tterm-backup");
    assert_eq!(retried_path, output_path);
    assert!(state.take_retry().is_none());
}
