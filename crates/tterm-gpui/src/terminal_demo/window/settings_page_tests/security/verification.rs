//! Verification before a saved password leaves the app.

use super::*;

#[gpui_kit::test]
fn revealing_a_saved_password_verifies_with_the_master_password_and_hides_again(
    cx: &mut TestAppContext,
) {
    let Some(root) = isolated_root(
        module_path!(),
        "revealing_a_saved_password_verifies_with_the_master_password_and_hides_again",
    ) else {
        return;
    };
    open_isolated_storage(&root);
    let mut harness = security_harness(cx);
    let page = open_security_page(&mut harness);
    unlock_fresh_vault(&mut harness, &page);
    seed_profile("profile-reveal", "Reveal work", None);
    harness
        ._runtime
        .services
        .shared
        .secrets
        .save_password("profile-reveal", "hunter2")
        .expect("save a password for the seeded profile");
    harness.visual.update(|_, cx| {
        page.update(cx, |page, cx| page.reload(cx));
    });
    wait_for(&mut harness, &page, "the saved password", |state| {
        state.saved_secrets.len() == 1
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        bound(harness.visual, SAVED_SECRETS_VERIFICATION_METHOD_ID),
        "password mode explains how showing a password is confirmed"
    );

    click_id(
        harness.visual,
        &format!("{SAVED_SECRET_REVEAL_PREFIX}profile-reveal"),
    );
    wait_for(&mut harness, &page, "the verification prompt", |state| {
        state.verification.is_some()
    });
    let purpose = harness.visual.update(|_, cx| {
        page.read(cx)
            .state()
            .verification
            .as_ref()
            .map(|prompt| prompt.purpose)
    });
    assert_eq!(
        purpose,
        Some(tterm_core::ssh::secret_store::verification::VerificationPurpose::Reveal)
    );
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(bound(harness.visual, VERIFY_DIALOG_ID));

    fill(&mut harness, VERIFY_PASSWORD_ID, "first");
    click(harness.visual, VERIFY_SUBMIT_ID);
    wait_for(&mut harness, &page, "the revealed password", |state| {
        state.revealed_password.as_deref() == Some("hunter2")
    });
    assert!(
        !bound(harness.visual, VERIFY_DIALOG_ID),
        "a successful verification closes the prompt"
    );

    harness
        .visual
        .executor()
        .advance_clock(Duration::from_secs(10));
    wait_for(&mut harness, &page, "the password to hide again", |state| {
        state.revealed_password.is_none() && state.revealed_secret_key.is_none()
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn exporting_a_key_verifies_as_a_sensitive_action(cx: &mut TestAppContext) {
    let Some(root) = isolated_root(
        module_path!(),
        "exporting_a_key_verifies_as_a_sensitive_action",
    ) else {
        return;
    };
    open_isolated_storage(&root);
    let mut harness = security_harness(cx);
    let page = open_security_page(&mut harness);
    unlock_fresh_vault(&mut harness, &page);
    let key = import_key(&mut harness, &page, &generated_private_key(), "work-key");
    let directory = tempfile::tempdir().expect("an export directory");
    let path = directory.path().join("exported-key");
    let target = path.to_string_lossy().into_owned();
    let key_id = key.id.clone();

    harness.visual.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.export_key(key_id.clone(), target.clone(), false, cx);
        });
    });
    wait_for(&mut harness, &page, "the export verification", |state| {
        state.verification.is_some()
    });
    let purpose = harness.visual.update(|_, cx| {
        page.read(cx)
            .state()
            .verification
            .as_ref()
            .map(|prompt| prompt.purpose)
    });
    assert_eq!(
        purpose,
        Some(tterm_core::ssh::secret_store::verification::VerificationPurpose::Sensitive),
        "exporting a key sends it out of the app"
    );

    fill(&mut harness, VERIFY_PASSWORD_ID, "first");
    click(harness.visual, VERIFY_SUBMIT_ID);
    wait_for(&mut harness, &page, "the exported key", |state| {
        state
            .notice
            .as_ref()
            .is_some_and(|notice| notice.title == "Key exported")
    });
    assert!(path.exists(), "the key file was written");
    let description = harness.visual.update(|_, cx| {
        page.read(cx)
            .state()
            .notice
            .as_ref()
            .and_then(|notice| notice.description.clone())
    });
    assert!(
        description
            .as_deref()
            .is_some_and(|text| text.contains(&target)),
        "the feedback names where the key went: {description:?}"
    );
    harness.visual.update(|window, _| window.remove_window());
}
