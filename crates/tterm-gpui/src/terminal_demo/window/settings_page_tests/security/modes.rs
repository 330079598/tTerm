//! The storage mode chips.

use super::*;

#[gpui_kit::test]
fn choosing_a_storage_mode_switches_without_a_confirmation_dialog(cx: &mut TestAppContext) {
    let Some(root) = isolated_root(
        module_path!(),
        "choosing_a_storage_mode_switches_without_a_confirmation_dialog",
    ) else {
        return;
    };
    open_isolated_storage(&root);
    let mut harness = security_harness(cx);
    let page = open_security_page(&mut harness);
    unlock_fresh_vault(&mut harness, &page);

    click(harness.visual, MODE_MEMORY_ID);
    let mut switched_without_asking = true;
    wait_for(&mut harness, &page, "the memory mode", |state| {
        switched_without_asking &= state.confirm.is_none();
        state.status.storage_mode == "memory"
    });
    assert!(
        switched_without_asking,
        "the reference tab switches at once instead of asking"
    );
    wait_for(&mut harness, &page, "the mode feedback", |state| {
        state
            .notice
            .as_ref()
            .is_some_and(|notice| notice.title == "Unlock method saved")
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(!bound(harness.visual, CONFIRM_DIALOG_ID));
    assert!(bound(harness.visual, SECURITY_NOTICE_ID));
    harness.visual.update(|window, _| window.remove_window());
}
