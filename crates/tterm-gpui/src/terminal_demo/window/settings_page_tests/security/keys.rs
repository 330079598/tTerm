//! The key vault row: its public key, certificate and delete warning.

use super::*;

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
            Some(crate::security_setting::state::SecurityConfirmKind::DeleteVaultKey {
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
