//! The key vault row: its public key, certificate and delete warning.

use super::*;
use crate::settings::security::{IMPORT_PEM_ID, IMPORT_SOURCE_FILE_ID, IMPORT_SOURCE_PASTE_ID};

#[gpui_kit::test]
fn enter_switches_the_import_source_without_submitting(cx: &mut TestAppContext) {
    let Some(root) = isolated_root(
        module_path!(),
        "enter_switches_the_import_source_without_submitting",
    ) else {
        return;
    };
    open_isolated_storage(&root);
    let mut harness = security_harness(cx);
    let page = open_security_page(&mut harness);
    unlock_fresh_vault(&mut harness, &page);
    click(harness.visual, SSH_KEYS_IMPORT_ID);
    wait_for(&mut harness, &page, "the import dialog", |state| {
        state.import_key.is_some()
    });
    click(harness.visual, IMPORT_SOURCE_FILE_ID);
    // The settings harness mounts the workspace without Root's Tab binding.
    harness.visual.update(|window, cx| {
        window.focus_next(cx);
        window.render_frame(cx);
        assert_eq!(window.find(IMPORT_SOURCE_PASTE_ID).focused(), Some(true));
        window.press("enter", cx);
        window.render_frame(cx);
    });
    assert!(harness.visual.debug_bounds(IMPORT_PEM_ID).is_some());
    assert!(harness.visual.debug_bounds(IMPORT_PATH_ID).is_none());
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn the_key_row_copies_its_public_key_and_changes_its_certificate(cx: &mut TestAppContext) {
    let Some(root) = isolated_root(
        module_path!(),
        "the_key_row_copies_its_public_key_and_changes_its_certificate",
    ) else {
        return;
    };
    open_isolated_storage(&root);
    let mut harness = security_harness(cx);
    let page = open_security_page(&mut harness);
    unlock_fresh_vault(&mut harness, &page);
    let (private_key, public_key) = generated_key_pair();
    let key = import_key(&mut harness, &page, &private_key, "work-key");

    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        bound(
            harness.visual,
            &format!("{SSH_KEY_COPY_PUBLIC_PREFIX}{}", key.id)
        ),
        "every key offers its public half"
    );
    assert!(
        bound(harness.visual, &format!("{SSH_KEY_CERT_PREFIX}{}", key.id)),
        "every key offers a certificate"
    );
    assert!(
        !bound(
            harness.visual,
            &format!("{SSH_KEY_REMOVE_CERT_PREFIX}{}", key.id)
        ),
        "a key without a certificate has nothing to remove"
    );

    click_id(
        harness.visual,
        &format!("{SSH_KEY_COPY_PUBLIC_PREFIX}{}", key.id),
    );
    let copied = harness
        .visual
        .read(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some(key.public_key.as_str()));
    wait_for(&mut harness, &page, "the copy feedback", |state| {
        state
            .notice
            .as_ref()
            .is_some_and(|notice| notice.title == "Public key copied")
    });

    let directory = tempfile::tempdir().expect("a certificate directory");
    let certificate_path = directory.path().join("id_ed25519-cert.pub");
    std::fs::write(&certificate_path, certificate_for(&public_key))
        .expect("write the test certificate");
    let certificate = certificate_path.to_string_lossy().into_owned();
    let key_id = key.id.clone();
    harness.visual.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.set_key_certificate(key_id.clone(), Some(certificate.clone()), cx);
        });
    });
    wait_for(&mut harness, &page, "the stored certificate", |state| {
        state.vault_keys[0].has_certificate
    });
    wait_for(&mut harness, &page, "the certificate feedback", |state| {
        state
            .notice
            .as_ref()
            .is_some_and(|notice| notice.title == "Certificate saved")
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        bound(
            harness.visual,
            &format!("{SSH_KEY_REMOVE_CERT_PREFIX}{}", key.id)
        ),
        "a key with a certificate can have it removed"
    );

    click_id(
        harness.visual,
        &format!("{SSH_KEY_REMOVE_CERT_PREFIX}{}", key.id),
    );
    wait_for(&mut harness, &page, "the removed certificate", |state| {
        !state.vault_keys[0].has_certificate
    });
    wait_for(&mut harness, &page, "the removal feedback", |state| {
        state
            .notice
            .as_ref()
            .is_some_and(|notice| notice.title == "Certificate removed")
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn the_delete_key_question_warns_about_the_connections_that_use_it(cx: &mut TestAppContext) {
    let Some(root) = isolated_root(
        module_path!(),
        "the_delete_key_question_warns_about_the_connections_that_use_it",
    ) else {
        return;
    };
    open_isolated_storage(&root);
    let mut harness = security_harness(cx);
    let page = open_security_page(&mut harness);
    unlock_fresh_vault(&mut harness, &page);
    let key = import_key(&mut harness, &page, &generated_private_key(), "work-key");

    seed_profile("profile-key", "Work laptop", Some(&key.id));
    harness.visual.update(|_, cx| {
        page.update(cx, |page, cx| page.reload(cx));
    });
    wait_for(&mut harness, &page, "the key's users", |state| {
        state
            .vault_keys
            .first()
            .is_some_and(|key| !key.used_by.is_empty())
    });

    click_id(
        harness.visual,
        &format!("{SSH_KEY_DELETE_PREFIX}{}", key.id),
    );
    wait_for(&mut harness, &page, "the delete confirmation", |state| {
        state.confirm.is_some()
    });
    let (confirm, used_by) = harness.visual.update(|_, cx| {
        let page = page.read(cx);
        match &page.state().confirm {
            Some(crate::settings::security::state::SecurityConfirmKind::DeleteVaultKey {
                used_by,
                ..
            }) => (true, used_by.clone()),
            _ => (false, Vec::new()),
        }
    });
    assert!(confirm, "the key asks before it is deleted");
    assert_eq!(used_by, ["Work laptop"]);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(bound(harness.visual, CONFIRM_DIALOG_ID));
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn ssh_key_vault_search_select_and_bulk_delete(cx: &mut TestAppContext) {
    let Some(root) = isolated_root(
        module_path!(),
        "ssh_key_vault_search_select_and_bulk_delete",
    ) else {
        return;
    };
    open_isolated_storage(&root);
    let mut harness = security_harness(cx);
    let page = open_security_page(&mut harness);
    unlock_fresh_vault(&mut harness, &page);
    let first = import_key_into_vault(&mut harness, &page, &generated_private_key(), "prod-one", 1);
    let second =
        import_key_into_vault(&mut harness, &page, &generated_private_key(), "prod-two", 2);
    let remaining = import_key_into_vault(
        &mut harness,
        &page,
        &generated_private_key(),
        "staging-key",
        3,
    );
    seed_profile("profile-key", "Prod Laptop", Some(&first.id));
    harness.visual.update(|_, cx| {
        page.update(cx, |page, cx| page.reload(cx));
    });
    wait_for(&mut harness, &page, "the key's users", |state| {
        state
            .vault_keys
            .iter()
            .any(|key| key.used_by.iter().any(|name| name == "Prod Laptop"))
    });

    fill(&mut harness, SSH_KEYS_SEARCH_ID, "prod");
    wait_for(&mut harness, &page, "the filtered keys", |state| {
        state.filtered_vault_keys().len() == 2
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(bound(
        harness.visual,
        &format!("{SSH_KEY_ROW_PREFIX}{}", first.id)
    ));
    assert!(bound(
        harness.visual,
        &format!("{SSH_KEY_ROW_PREFIX}{}", second.id)
    ));
    assert!(!bound(
        harness.visual,
        &format!("{SSH_KEY_ROW_PREFIX}{}", remaining.id)
    ));

    click(harness.visual, SSH_KEYS_SELECT_ALL_ID);
    wait_for(
        &mut harness,
        &page,
        "the filtered keys to be selected",
        |state| state.selected_vault_key_ids.len() == 2,
    );
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(bound(harness.visual, SSH_KEYS_DELETE_SELECTED_ID));
    assert_eq!(
        element_label(harness.visual, SSH_KEYS_DELETE_SELECTED_ID).as_deref(),
        Some("Delete selected (2)")
    );

    click(harness.visual, SSH_KEYS_DELETE_SELECTED_ID);
    wait_for(&mut harness, &page, "the delete confirmation", |state| {
        state.confirm.is_some()
    });
    let (ids, used_by) = harness
        .visual
        .update(|_, cx| match &page.read(cx).state().confirm {
            Some(crate::settings::security::state::SecurityConfirmKind::DeleteVaultKeys {
                ids,
                used_by,
            }) => (ids.clone(), used_by.clone()),
            _ => (Vec::new(), Vec::new()),
        });
    let mut ids = ids;
    let mut expected = vec![first.id.clone(), second.id.clone()];
    ids.sort();
    expected.sort();
    assert_eq!(ids, expected);
    assert_eq!(used_by, ["Prod Laptop"]);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(bound(harness.visual, CONFIRM_DIALOG_ID));

    click(harness.visual, CONFIRM_ACCEPT_ID);
    wait_for(&mut harness, &page, "the deleted keys", |state| {
        state.confirm.is_none() && state.vault_keys.len() == 1
    });
    wait_for(&mut harness, &page, "the key notice", |state| {
        state
            .notice
            .as_ref()
            .is_some_and(|notice| notice.title == "Key deleted")
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(bound(harness.visual, SECURITY_NOTICE_ID));
    let left = harness.visual.update(|_, cx| {
        page.read(cx)
            .state()
            .vault_keys
            .iter()
            .map(|key| key.id.clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(left, vec![remaining.id.clone()]);
    let secrets = harness._runtime.services.shared.secrets.clone();
    let runtime = harness._runtime.services.shared.runtime.clone();
    let stored = runtime
        .block_on(tterm_core::ssh::key_vault::list_vault_keys_service(secrets))
        .expect("read the vault keys");
    let stored_ids = stored.into_iter().map(|key| key.id).collect::<Vec<_>>();
    assert_eq!(stored_ids, vec![remaining.id.clone()]);
    assert!(!stored_ids.contains(&first.id));
    assert!(!stored_ids.contains(&second.id));
    harness.visual.update(|window, _| window.remove_window());
}
