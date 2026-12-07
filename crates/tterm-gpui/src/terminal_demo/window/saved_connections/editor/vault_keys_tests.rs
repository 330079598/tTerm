//! Regressions for the editor's key vault source switch and key picker.

use std::sync::{Arc, Mutex};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{App, Entity, MouseButton, TestAppContext, VisualTestContext, point, px};
use tterm_core::config::AppConfig;
use tterm_core::profiles::launch::SavedSshProfileSummary;
use tterm_core::ssh::key_vault::key_reference;
use tterm_core::ssh::key_vault::{ImportVaultKeyInput, VaultKeySummary};

use super::super::profile::{AuthKind, JumpHostErrorField, ProfileDraft};
use super::super::{
    EDIT_BUTTON_ID, EDITOR_AUTH_KEY_ID, EDITOR_SAVE_ID, EMPTY_NEW_BUTTON_ID, OPEN_BUTTON_ID,
    SavedConnectionsUi,
};
use super::jump_hosts::{JUMP_HOSTS_TOGGLE_ID, jump_host_field_id};
use super::state::EditorField;
use super::vault_keys::{
    KeySource, KeyVaultTarget, VaultSaveFeedback, vault_hint_id, vault_key_option_id,
    vault_unknown_option_id,
};
use super::{EDITOR_KEY_SOURCE_FILE_ID, EDITOR_KEY_SOURCE_VAULT_ID, EDITOR_SAVE_KEY_TO_VAULT_ID};
use crate::terminal_demo::command::CommandSpec;
use crate::terminal_demo::runtime::{GpuiRuntime, test_runtime};
use crate::terminal_demo::window::Prototype;
use crate::terminal_demo::window::split_session_tests::make_workspace_with;

struct Harness<'a> {
    _runtime: GpuiRuntime,
    root: Entity<Prototype>,
    visual: &'a mut VisualTestContext,
}

const FIRST_ROW: &str = "saved-connections-row-0";
const MAIN: KeyVaultTarget = KeyVaultTarget::Main;
const HOP: KeyVaultTarget = KeyVaultTarget::JumpHost(0);

fn shell() -> CommandSpec {
    #[cfg(windows)]
    let (program, args) = ("cmd.exe", vec!["/d".into(), "/q".into()]);
    #[cfg(not(windows))]
    let (program, args) = ("/bin/sh", vec!["-i".into()]);
    CommandSpec::Program {
        program: program.into(),
        args,
    }
}

fn harness<'a>(cx: &'a mut TestAppContext) -> Harness<'a> {
    let mut runtime = test_runtime();
    let events = std::mem::replace(
        &mut runtime.events,
        tokio::sync::mpsc::unbounded_channel().1,
    );
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_terminal_view::view::bind_keys(cx);
    });
    let (root, visual) = cx.add_window_view(|_, cx| {
        make_workspace_with(&runtime, events, shell(), AppConfig::default(), cx)
    });
    Harness {
        _runtime: runtime,
        root,
        visual,
    }
}

fn summary(id: &str, name: &str) -> SavedSshProfileSummary {
    SavedSshProfileSummary {
        id: id.to_string(),
        name: name.to_string(),
        username: Some("deploy".to_string()),
        host: Some("host.example".to_string()),
        port: Some(22),
        group_path: None,
        auth_method: Some("key".to_string()),
        use_jump_host: None,
        jump_hosts: Vec::new(),
    }
}

fn key(id: &str, name: &str, passphrase_saved: bool) -> VaultKeySummary {
    VaultKeySummary {
        id: id.to_string(),
        name: name.to_string(),
        algorithm: "ssh-ed25519".to_string(),
        fingerprint: "SHA256:0123456789abcdef".to_string(),
        public_key: "ssh-ed25519 AAAAC3Nza test".to_string(),
        encrypted: passphrase_saved,
        passphrase_saved,
        has_certificate: false,
        certificate_valid_before: None,
        created_at: 0,
        used_by: Vec::new(),
    }
}

fn draft_with_vault_key(id: &str) -> ProfileDraft {
    ProfileDraft {
        id: Some("edit-me".to_string()),
        name: "Edit Me".to_string(),
        host: "host.example".to_string(),
        port: "22".to_string(),
        username: "deploy".to_string(),
        auth: AuthKind::Key,
        key_path: key_reference(id),
        ..ProfileDraft::default()
    }
}

fn picker<'a>(root: &'a Entity<Prototype>, cx: &'a App) -> &'a SavedConnectionsUi {
    root.read(cx).ui.saved_connections.read(cx)
}

fn with_picker(
    root: &Entity<Prototype>,
    cx: &mut App,
    update: impl FnOnce(&mut SavedConnectionsUi, &mut gpui_kit::Context<SavedConnectionsUi>),
) {
    let picker = root.read(cx).ui.saved_connections.clone();
    picker.update(cx, update);
}

/// Leaks a generated selector so a debug lookup can take a `'static` one.
fn selector(id: String) -> &'static str {
    Box::leak(id.into_boxed_str())
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    visual.update(|window, cx| window.render_frame(cx));
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} should be laid out"));
    let center = bounds.center();
    visual.simulate_mouse_down(center, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(center, MouseButton::Left, Default::default());
    visual.update(|window, cx| window.render_frame(cx));
}

fn is_laid_out(visual: &mut VisualTestContext, selector: &'static str) -> bool {
    visual.update(|window, cx| window.render_frame(cx));
    visual.debug_bounds(selector).is_some()
}

/// Scrolls the editor body until one control sits fully inside the visible
/// body, so a click reaches it however long the columns above it are.
fn scroll_into_view(harness: &mut Harness<'_>, target: &'static str) {
    let root = harness.root.clone();
    for _ in 0..6 {
        harness.visual.update(|window, cx| window.render_frame(cx));
        let Some(bounds) = harness.visual.debug_bounds(target) else {
            return;
        };
        let (offset, viewport_top, viewport_bottom) = harness.visual.read(|cx| {
            let editor = picker(&root, cx)
                .editor
                .as_ref()
                .expect("the editor is open");
            let offset = f32::from(editor.body_scroll.offset().y);
            let viewport = editor.body_scroll.bounds();
            (
                offset,
                f32::from(viewport.origin.y),
                f32::from(viewport.bottom()),
            )
        });
        let top = f32::from(bounds.origin.y);
        let height = f32::from(bounds.size.height);
        let margin = 12.0;
        if top >= viewport_top + margin && top + height <= viewport_bottom - margin {
            return;
        }
        let desired = (viewport_top + viewport_bottom) / 2.0;
        let next = offset + (desired - (top + height / 2.0));
        harness.visual.update(|window, cx| {
            with_picker(&root, cx, |picker, _| {
                if let Some(editor) = picker.editor.as_ref() {
                    editor.body_scroll.set_offset(point(px(0.0), px(next)));
                }
            });
            window.render_frame(cx);
        });
    }
}

fn open_picker(harness: &mut Harness<'_>) {
    click(harness.visual, OPEN_BUTTON_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
}

fn open_blank_editor(harness: &mut Harness<'_>) {
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(Vec::new()), cx);
        });
    });
    open_picker(harness);
    click(harness.visual, EMPTY_NEW_BUTTON_ID);
    click(harness.visual, EDITOR_AUTH_KEY_ID);
}

fn open_loaded_editor(harness: &mut Harness<'_>, id: &str, name: &str, draft: ProfileDraft) {
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(vec![summary(id, name)]), cx);
            picker.set_editor_load_for_test(Ok(draft));
            picker.set_editor_save_for_test(Ok(id.to_string()));
        });
    });
    open_picker(harness);
    click(harness.visual, FIRST_ROW);
    click(harness.visual, EDIT_BUTTON_ID);
}

fn focus_field(harness: &mut Harness<'_>, field: EditorField) {
    let root = harness.root.clone();
    harness.visual.update(|window, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.focus_editor_field_for_test(field, window, cx);
        });
    });
}

fn type_into(harness: &mut Harness<'_>, field: EditorField, text: &str) {
    focus_field(harness, field);
    harness.visual.simulate_input(text);
}

fn focus_hop_field(harness: &mut Harness<'_>, index: usize, field: JumpHostErrorField) {
    let root = harness.root.clone();
    harness.visual.update(|window, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.focus_jump_host_field_for_test(index, field, window, cx);
        });
    });
}

fn type_hop(harness: &mut Harness<'_>, index: usize, field: JumpHostErrorField, text: &str) {
    focus_hop_field(harness, index, field);
    harness.visual.simulate_input(text);
}

fn editor_draft(harness: &Harness<'_>) -> ProfileDraft {
    harness.visual.read(|cx| {
        picker(&harness.root, cx)
            .editor_draft_for_test(cx)
            .expect("the editor is open")
    })
}

fn key_source(harness: &Harness<'_>, target: KeyVaultTarget) -> KeySource {
    harness.visual.read(|cx| {
        picker(&harness.root, cx)
            .editor_key_source_for_test(target, cx)
            .expect("the editor is open")
    })
}

fn feedback(harness: &Harness<'_>, target: KeyVaultTarget) -> Option<VaultSaveFeedback> {
    harness
        .visual
        .read(|cx| picker(&harness.root, cx).editor_vault_feedback_for_test(target))
}

fn hint(harness: &Harness<'_>, target: KeyVaultTarget) -> Option<(String, bool)> {
    harness
        .visual
        .read(|cx| picker(&harness.root, cx).editor_vault_hint_for_test(target, cx))
}

fn install_vault_keys(harness: &mut Harness<'_>, result: Result<Vec<VaultKeySummary>, String>) {
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_editor_vault_keys_for_test(result.clone(), cx);
        });
    });
}

fn install_import(
    harness: &mut Harness<'_>,
    result: Result<VaultKeySummary, String>,
    captured: Arc<Mutex<Vec<ImportVaultKeyInput>>>,
) {
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, _| {
            picker.set_editor_vault_import_for_test(move |input| {
                captured
                    .lock()
                    .expect("the import capture")
                    .push(input.clone());
                result.clone()
            });
        });
    });
}

fn type_key_file(harness: &mut Harness<'_>, path: &str, passphrase: &str) {
    type_into(harness, EditorField::KeyPath, path);
    type_into(harness, EditorField::KeyPassphrase, passphrase);
}

fn complete_main_form(harness: &mut Harness<'_>) {
    type_into(harness, EditorField::Name, "Box");
    type_into(harness, EditorField::Host, "prod.example");
    type_into(harness, EditorField::Username, "deploy");
}

#[gpui_kit::test]
fn switching_a_key_field_between_the_file_and_the_vault_clears_it(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    open_blank_editor(&mut harness);
    install_vault_keys(&mut harness, Ok(vec![key("k1", "Work key", false)]));
    type_key_file(&mut harness, "~/.ssh/id_ed25519", "");

    assert_eq!(key_source(&harness, MAIN), KeySource::File);
    assert_eq!(
        editor_draft(&harness).key_path,
        "~/.ssh/id_ed25519",
        "the file source keeps the typed path"
    );

    scroll_into_view(&mut harness, EDITOR_KEY_SOURCE_VAULT_ID);
    click(harness.visual, EDITOR_KEY_SOURCE_VAULT_ID);
    assert_eq!(key_source(&harness, MAIN), KeySource::Vault);
    assert_eq!(
        editor_draft(&harness).key_path,
        "",
        "a file path means nothing to the vault"
    );
    let option = selector(vault_key_option_id(MAIN, "k1"));
    assert!(
        is_laid_out(harness.visual, option),
        "the vault shows its keys after the switch"
    );

    scroll_into_view(&mut harness, EDITOR_KEY_SOURCE_FILE_ID);
    click(harness.visual, EDITOR_KEY_SOURCE_FILE_ID);
    assert_eq!(key_source(&harness, MAIN), KeySource::File);
    assert_eq!(
        editor_draft(&harness).key_path,
        "",
        "a vault key means nothing to the file source"
    );
}

#[gpui_kit::test]
fn a_saved_vault_key_opens_on_the_vault_and_selecting_another_writes_its_reference(
    cx: &mut TestAppContext,
) {
    let mut harness = harness(cx);
    let draft = draft_with_vault_key("k1");
    open_loaded_editor(&mut harness, "edit-me", "Edit Me", draft);
    install_vault_keys(
        &mut harness,
        Ok(vec![
            key("k1", "Work key", false),
            key("k2", "Home key", false),
        ]),
    );

    assert_eq!(
        key_source(&harness, MAIN),
        KeySource::Vault,
        "a tterm-key: path opens in vault mode"
    );
    assert_eq!(editor_draft(&harness).key_path, "tterm-key:k1");

    let home = selector(vault_key_option_id(MAIN, "k2"));
    scroll_into_view(&mut harness, home);
    click(harness.visual, home);
    assert_eq!(
        editor_draft(&harness).key_path,
        "tterm-key:k2",
        "choosing an option points the field at that key"
    );

    click(harness.visual, EDITOR_SAVE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let submitted = picker(&harness.root, cx)
            .submitted_editor_draft_for_test()
            .expect("the draft");
        assert_eq!(submitted.key_path, "tterm-key:k2");
    });
}

#[gpui_kit::test]
fn saving_a_key_file_to_the_vault_switches_the_field_to_the_copy(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    open_blank_editor(&mut harness);
    install_vault_keys(&mut harness, Ok(Vec::new()));
    let captured = Arc::new(Mutex::new(Vec::new()));
    install_import(
        &mut harness,
        Ok(key("new-key", "id_ed25519", false)),
        Arc::clone(&captured),
    );
    complete_main_form(&mut harness);
    type_key_file(&mut harness, " ~/.ssh/id_ed25519 ", "secret");

    scroll_into_view(&mut harness, EDITOR_SAVE_KEY_TO_VAULT_ID);
    click(harness.visual, EDITOR_SAVE_KEY_TO_VAULT_ID);

    let captured = captured.lock().expect("the import capture");
    assert_eq!(captured.len(), 1, "one import was requested");
    assert_eq!(captured[0].path, "~/.ssh/id_ed25519", "the path is trimmed");
    assert_eq!(captured[0].passphrase.as_deref(), Some("secret"));
    assert!(!captured[0].remember_passphrase);
    assert!(captured[0].certificate_path.is_none());
    drop(captured);

    let draft = editor_draft(&harness);
    assert_eq!(draft.key_path, "tterm-key:new-key");
    assert_eq!(key_source(&harness, MAIN), KeySource::Vault);
    assert_eq!(
        harness
            .visual
            .read(|cx| picker(&harness.root, cx).editor_vault_key_ids_for_test()),
        vec!["new-key".to_string()]
    );
    match feedback(&harness, MAIN) {
        Some(VaultSaveFeedback::Success(text)) => {
            assert!(text.contains("id_ed25519"), "unexpected feedback: {text}")
        }
        other => panic!("expected saved feedback, got {other:?}"),
    }
    let expected_hint = harness
        .visual
        .read(|cx| picker(&harness.root, cx).editor_vault_hint_for_test(MAIN, cx));
    assert!(
        matches!(expected_hint, Some((text, false)) if text.contains("id_ed25519")),
        "the vault hint confirms the import"
    );
    let hint_node = selector(vault_hint_id(MAIN));
    assert!(is_laid_out(harness.visual, hint_node));

    click(harness.visual, EDITOR_SAVE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let submitted = picker(&harness.root, cx)
            .submitted_editor_draft_for_test()
            .expect("the draft");
        assert_eq!(submitted.key_path, "tterm-key:new-key");
    });
}

#[gpui_kit::test]
fn a_failed_save_keeps_the_typed_path_and_shows_a_destructive_error(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    open_blank_editor(&mut harness);
    install_vault_keys(&mut harness, Ok(Vec::new()));
    install_import(
        &mut harness,
        Err("The key file is not readable".to_string()),
        Arc::new(Mutex::new(Vec::new())),
    );
    type_key_file(&mut harness, "~/.ssh/broken", "secret");

    scroll_into_view(&mut harness, EDITOR_SAVE_KEY_TO_VAULT_ID);
    click(harness.visual, EDITOR_SAVE_KEY_TO_VAULT_ID);

    assert_eq!(editor_draft(&harness).key_path, "~/.ssh/broken");
    assert_eq!(key_source(&harness, MAIN), KeySource::File);
    match feedback(&harness, MAIN) {
        Some(VaultSaveFeedback::Error(text)) => {
            assert!(
                text.contains("not readable"),
                "the backend message should survive: {text}"
            );
        }
        other => panic!("expected an error, got {other:?}"),
    }
    let hint_node = selector(vault_hint_id(MAIN));
    assert!(
        is_laid_out(harness.visual, hint_node),
        "the file source still shows the import error"
    );
}

#[gpui_kit::test]
fn the_vault_hint_explains_an_unreadable_empty_or_missing_key(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    open_blank_editor(&mut harness);
    install_vault_keys(&mut harness, Err("database locked".to_string()));
    scroll_into_view(&mut harness, EDITOR_KEY_SOURCE_VAULT_ID);
    click(harness.visual, EDITOR_KEY_SOURCE_VAULT_ID);
    match hint(&harness, MAIN) {
        Some((text, true)) => assert!(
            text.contains("database locked"),
            "the read failure should be shown: {text}"
        ),
        other => panic!("expected the unreadable hint, got {other:?}"),
    }

    install_vault_keys(&mut harness, Ok(Vec::new()));
    match hint(&harness, MAIN) {
        Some((text, false)) => assert!(
            text.contains("empty"),
            "an empty vault should say so: {text}"
        ),
        other => panic!("expected the empty hint, got {other:?}"),
    }
}

#[gpui_kit::test]
fn a_missing_vault_key_is_marked_unknown_and_explained(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let draft = draft_with_vault_key("gone");
    open_loaded_editor(&mut harness, "edit-me", "Edit Me", draft);
    install_vault_keys(&mut harness, Ok(vec![key("k1", "Work key", false)]));

    match hint(&harness, MAIN) {
        Some((text, true)) => assert!(
            text.contains("not in the key vault"),
            "the missing key should be explained: {text}"
        ),
        other => panic!("expected the missing hint, got {other:?}"),
    }
    let unknown = selector(vault_unknown_option_id(MAIN));
    assert!(
        is_laid_out(harness.visual, unknown),
        "the unknown key should be marked"
    );
}

#[gpui_kit::test]
fn a_vault_key_with_a_saved_passphrase_says_so(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let draft = draft_with_vault_key("k1");
    open_loaded_editor(&mut harness, "edit-me", "Edit Me", draft);
    install_vault_keys(&mut harness, Ok(vec![key("k1", "Work key", true)]));

    match hint(&harness, MAIN) {
        Some((text, false)) => assert!(
            text.contains("passphrase is saved"),
            "the saved passphrase should be named: {text}"
        ),
        other => panic!("expected the passphrase hint, got {other:?}"),
    }
}

#[gpui_kit::test]
fn a_manual_hop_can_save_a_key_file_and_pick_a_vault_key(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    open_blank_editor(&mut harness);
    install_vault_keys(
        &mut harness,
        Ok(vec![
            key("k1", "Work key", false),
            key("k2", "Home key", false),
        ]),
    );
    let captured = Arc::new(Mutex::new(Vec::new()));
    install_import(
        &mut harness,
        Ok(key("hop-key", "hop_ed25519", false)),
        Arc::clone(&captured),
    );
    scroll_into_view(&mut harness, JUMP_HOSTS_TOGGLE_ID);
    click(harness.visual, JUMP_HOSTS_TOGGLE_ID);
    type_hop(&mut harness, 0, JumpHostErrorField::Host, "bastion.example");
    type_hop(&mut harness, 0, JumpHostErrorField::Username, "jump");
    let hop_auth_key = selector(jump_host_field_id(0, "auth-key"));
    scroll_into_view(&mut harness, hop_auth_key);
    click(harness.visual, hop_auth_key);
    type_hop(&mut harness, 0, JumpHostErrorField::KeyPath, "~/.ssh/hop");

    let save = selector(jump_host_field_id(0, "save-key-to-vault"));
    scroll_into_view(&mut harness, save);
    click(harness.visual, save);
    assert_eq!(
        editor_draft(&harness).jump_hosts[0].key_path,
        "tterm-key:hop-key"
    );
    assert_eq!(key_source(&harness, HOP), KeySource::Vault);
    assert_eq!(
        captured.lock().expect("the import capture").len(),
        1,
        "the hop requested one import"
    );

    let work = selector(vault_key_option_id(HOP, "k1"));
    scroll_into_view(&mut harness, work);
    click(harness.visual, work);
    assert_eq!(
        editor_draft(&harness).jump_hosts[0].key_path,
        "tterm-key:k1"
    );

    complete_main_form(&mut harness);
    type_into(&mut harness, EditorField::KeyPath, "~/.ssh/id_ed25519");
    click(harness.visual, EDITOR_SAVE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let submitted = picker(&harness.root, cx)
            .submitted_editor_draft_for_test()
            .expect("the draft");
        assert_eq!(submitted.jump_hosts[0].key_path, "tterm-key:k1");
    });
}
