//! Regressions for the saved SSH connection editor over a live workspace.

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, Context, Entity, MouseButton, TestAppContext, VisualTestContext, Window, point, px,
};
use tterm_core::config::AppConfig;
use tterm_core::config::tab_icons::TabIconStyle;
use tterm_core::connections::quick_connect::draft_profile_from_input;
use tterm_core::profiles::launch::SavedSshProfileSummary;
use tterm_core::proxy::ProxyChoice;

use super::super::profile::{AuthKind, JumpHostDraft, ProfileDraft};
use super::super::{
    EDIT_BUTTON_ID, EDITOR_AUTH_KEY_ID, EDITOR_AUTH_PASSWORD_ID, EDITOR_CANCEL_ID,
    EDITOR_KEY_PATH_ID, EDITOR_SAVE_ID, EMPTY_NEW_BUTTON_ID, NEW_BUTTON_ID, OPEN_BUTTON_ID,
    ROW_DUPLICATE_PREFIX, SavedConnectionsUi,
};
use super::draft::{EditorValues, build_draft, group_path_changed, invalid_field};
use super::session_view::{EDITOR_TAB_ICON_PICKER_ID, EDITOR_TAB_ICON_TOGGLE_ID};
use super::state::EditorField;
use super::view::EDITOR_BODY_ID;
use super::{
    EDITOR_AGENT_FORWARD_ID, EDITOR_AGENT_HINT_ID, EDITOR_AUTH_AGENT_ID,
    EDITOR_AUTH_INTERACTIVE_ID, EDITOR_BROWSE_CERTIFICATE_ID, EDITOR_BROWSE_KEY_ID,
    EDITOR_CERTIFICATE_PATH_HINT_ID, EDITOR_CERTIFICATE_PATH_ID, EDITOR_ENCODING_DESC_ID,
    EDITOR_ENCODING_ID, EDITOR_GROUP_ID, EDITOR_GROUP_OPTION_PREFIX, EDITOR_INTERACTIVE_HINT_ID,
    EDITOR_KEEPALIVE_COUNT_ID, EDITOR_KEEPALIVE_DESC_ID, EDITOR_KEEPALIVE_INTERVAL_ID,
    EDITOR_KEY_PASSPHRASE_ID, EDITOR_PASSWORD_ID, EDITOR_REMEMBER_PASSWORD_ID,
    EDITOR_SAVE_AND_CONNECT_ID, EDITOR_SAVED_PASSWORD_HINT_ID, EDITOR_SAVED_PASSWORD_ID,
    EDITOR_SUDO_AUTOFILL_ID, EDITOR_SUDO_HINT_ID, EDITOR_SUDO_PASSWORD_BADGE_ID,
    EDITOR_SUDO_PASSWORD_CLEAR_ID, EDITOR_SUDO_PASSWORD_ID, encoding_option_id,
};
use crate::app::command::CommandSpec;
use crate::app::runtime::{GpuiRuntime, test_runtime};
use crate::app::window::Prototype;
use crate::app::window::session::split_session_tests::make_workspace_with;

struct Harness<'a> {
    _runtime: GpuiRuntime,
    root: Entity<Prototype>,
    visual: &'a mut VisualTestContext,
}

const FIRST_ROW: &str = "saved-connections-row-0";
const SECOND_ROW: &str = "saved-connections-row-1";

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

fn summary(id: &str, name: &str, port: u16) -> SavedSshProfileSummary {
    SavedSshProfileSummary {
        id: id.to_string(),
        name: name.to_string(),
        username: Some("deploy".to_string()),
        host: Some("host.example".to_string()),
        port: Some(port),
        group_path: None,
        auth_method: None,
        use_jump_host: None,
        jump_hosts: Vec::new(),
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

/// Scrolls the editor body down by `offset` logical pixels, so a test can
/// reach the fields below the first screen.
fn scroll_body(harness: &mut Harness<'_>, offset: f32) {
    let root = harness.root.clone();
    harness.visual.update(|window, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.scroll_editor_body_for_test(-offset, cx);
        });
        window.render_frame(cx);
    });
}

fn open_picker(harness: &mut Harness<'_>) {
    click(harness.visual, OPEN_BUTTON_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
}

/// Whether a laid-out selector's centre is inside the visible editor body.
fn is_body_visible(harness: &mut Harness<'_>, selector: &'static str) -> bool {
    let Some(body) = harness.visual.debug_bounds(EDITOR_BODY_ID) else {
        return false;
    };
    let Some(target) = harness.visual.debug_bounds(selector) else {
        return false;
    };
    let center = target.center();
    center.x >= body.origin.x
        && center.x <= body.origin.x + body.size.width
        && center.y >= body.origin.y
        && center.y <= body.origin.y + body.size.height
}

/// Scrolls until the control is inside the body, then clicks it.
fn click_scrolled(harness: &mut Harness<'_>, selector: &'static str) {
    let mut offset = 0.0;
    while offset <= 6000.0 {
        scroll_body(harness, offset);
        if is_body_visible(harness, selector) {
            click(harness.visual, selector);
            return;
        }
        offset += 40.0;
    }
    panic!("{selector} never scrolled into the editor body");
}

fn tab_icon_swatch_in_body(harness: &mut Harness<'_>, color: &str) -> bool {
    let Some(body) = harness.visual.debug_bounds(EDITOR_BODY_ID) else {
        return false;
    };
    let id = gpui_kit::ElementId::Name(SavedConnectionsUi::tab_icon_color_id(color).into());
    let Some(target) = harness.visual.update(|window, _| window.try_find(id)) else {
        return false;
    };
    if !target.visible() {
        return false;
    }
    let target = target.bounds();
    let center = target.center();
    center.x >= body.origin.x
        && center.x <= body.origin.x + body.size.width
        && center.y >= body.origin.y
        && center.y <= body.origin.y + body.size.height
}

/// Scrolls the editor body to one tab-icon color swatch and clicks it.
fn click_tab_icon_swatch(harness: &mut Harness<'_>, color: &str) {
    let mut offset = 0.0;
    while offset <= 6000.0 {
        scroll_body(harness, offset);
        if tab_icon_swatch_in_body(harness, color) {
            let id = gpui_kit::ElementId::Name(SavedConnectionsUi::tab_icon_color_id(color).into());
            harness.visual.update(|window, cx| window.click(id, cx));
            harness.visual.update(|window, cx| window.render_frame(cx));
            return;
        }
        offset += 40.0;
    }
    panic!("the tab icon {color} swatch never scrolled into the editor body");
}

fn tab_icon_hex_open(harness: &mut Harness<'_>) -> bool {
    let id = gpui_kit::ElementId::Name(SavedConnectionsUi::tab_icon_color_id("hex").into());
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        window.try_find(id).is_some()
    })
}

fn focus_field(harness: &mut Harness<'_>, field: EditorField) {
    let root = harness.root.clone();
    harness.visual.update(|window, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.focus_editor_field_for_test(field, window, cx);
        });
    });
}

/// Focuses a field, clears it and types the new text through the keyboard.
fn retype(harness: &mut Harness<'_>, field: EditorField, previous: &str, text: &str) {
    focus_field(harness, field);
    for _ in 0..previous.chars().count() {
        harness.visual.simulate_keystrokes("backspace");
    }
    harness.visual.simulate_input(text);
}

/// The values Save would read from the open form.
fn editor_values(harness: &Harness<'_>) -> EditorValues {
    harness.visual.read(|cx| {
        picker(&harness.root, cx)
            .editor_values_for_test(cx)
            .expect("the editor is open")
    })
}

/// The draft Save would write from the open form.
fn editor_draft(harness: &Harness<'_>) -> ProfileDraft {
    harness.visual.read(|cx| {
        picker(&harness.root, cx)
            .editor_draft_for_test(cx)
            .expect("the editor is open")
    })
}

fn password_placeholder(harness: &Harness<'_>) -> String {
    harness.visual.read(|cx| {
        let picker = picker(&harness.root, cx);
        let editor = picker.editor.as_ref().expect("the editor is open");
        editor
            .password
            .read(cx)
            .presentation()
            .placeholder()
            .to_string()
    })
}

fn sudo_placeholder(harness: &Harness<'_>) -> String {
    harness.visual.read(|cx| {
        let picker = picker(&harness.root, cx);
        let editor = picker.editor.as_ref().expect("the editor is open");
        editor
            .sudo_password
            .read(cx)
            .presentation()
            .placeholder()
            .to_string()
    })
}

/// The editor's own pending sudo-password removal flag, before Save reads
/// the fields and folds a typed value into it.
fn clear_sudo_password_flag(harness: &Harness<'_>) -> bool {
    harness
        .visual
        .read(|cx| picker(&harness.root, cx).editor_clear_sudo_password_for_test())
}

fn blank_values() -> EditorValues {
    EditorValues {
        local: None,
        kind: super::super::profile::ProfileKind::Ssh,
        serial: tterm_core::serial::settings::default_serial_options(),
        name: "Box".to_string(),
        host: "example.com".to_string(),
        port: "22".to_string(),
        username: "root".to_string(),
        auth: AuthKind::Password,
        password: String::new(),
        remember_password: false,
        saved_password_available: false,
        ignore_saved_password: false,
        key_path: String::new(),
        key_passphrase: String::new(),
        certificate_path: String::new(),
        agent_forward: false,
        sudo_autofill: true,
        sudo_password: String::new(),
        clear_sudo_password: false,
        saved_sudo_password_available: false,
        use_jump_host: false,
        jump_hosts: Vec::new(),
        proxy: ProxyChoice::Default,
        keepalive_interval_secs: "15".to_string(),
        keepalive_count_max: "3".to_string(),
        encoding: "utf-8".to_string(),
        terminal_theme: String::new(),
        highlight_set: "default".to_string(),
        login_script: String::new(),
        ssh_shell_integration: None,
        session_log: None,
        sftp_start_directory: None,
        tab_icon: None,
        group_path: String::new(),
        group_changed: false,
    }
}

#[gpui_kit::test]
fn an_empty_library_creates_selects_and_cancels_a_connection(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(Vec::new()), cx);
            picker.set_editor_save_for_test(Ok("saved-new".to_string()));
        });
    });
    open_picker(&mut harness);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(picker.is_open());
        assert!(picker.profiles().is_empty());
    });
    assert!(
        harness.visual.debug_bounds(EMPTY_NEW_BUTTON_ID).is_some(),
        "the empty list should offer New Connection"
    );
    click(harness.visual, EMPTY_NEW_BUTTON_ID);
    harness.visual.update(|window, cx| {
        let picker = picker(&root, cx);
        assert!(picker.editor_is_open());
        assert!(picker.editor_name_focused_for_test(window, cx));
        let values = picker.editor_values_for_test(cx).expect("editor values");
        assert_eq!(values.port, "22", "a new connection starts on port 22");
    });
    assert!(
        harness.visual.debug_bounds(EDITOR_GROUP_ID).is_some(),
        "the group path field should be laid out"
    );
    harness.visual.simulate_input("Prod Box");
    focus_field(&mut harness, EditorField::Group);
    harness.visual.simulate_input("Prod / Web");
    focus_field(&mut harness, EditorField::Host);
    harness.visual.simulate_input("prod.example.com");
    focus_field(&mut harness, EditorField::Username);
    harness.visual.simulate_input("deploy");
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(EDITOR_KEY_PATH_ID).is_none(),
        "password sign-in must not show a key path field"
    );
    click(harness.visual, EDITOR_AUTH_KEY_ID);
    assert!(
        harness.visual.debug_bounds(EDITOR_KEY_PATH_ID).is_some(),
        "the key path appears only for key-file sign-in"
    );
    focus_field(&mut harness, EditorField::KeyPath);
    harness.visual.simulate_input("~/.ssh/id_ed25519");
    harness.visual.update(|_, cx| {
        let picker = picker(&root, cx);
        let values = picker.editor_values_for_test(cx).expect("editor values");
        assert_eq!(values.name, "Prod Box");
        assert_eq!(values.host, "prod.example.com");
        assert_eq!(values.username, "deploy");
        assert_eq!(values.auth, AuthKind::Key);
        assert_eq!(values.key_path, "~/.ssh/id_ed25519");
        assert_eq!(values.group_path, "Prod / Web");
        assert!(values.group_changed);
    });
    // The refresh after a save reads the real list asynchronously. Feed it
    // the saved summary before the save finishes so the new id can be found.
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(vec![summary("saved-new", "Prod Box", 22)]), cx);
        });
    });
    // Enter is the editor's save key; it must not fall through to the list's
    // Enter-to-open behavior while the form is open.
    harness.visual.simulate_keystrokes("enter");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(
            !picker.editor_is_open(),
            "a successful save returns to the list"
        );
        assert!(picker.is_open());
        assert_eq!(picker.profiles().len(), 1);
        assert_eq!(picker.selected_profile_id(), Some("saved-new"));
        assert!(!picker.is_opening());
        let submitted = picker.submitted_editor_draft_for_test().expect("draft");
        assert_eq!(submitted.auth, AuthKind::Key);
        assert_eq!(submitted.key_path, "~/.ssh/id_ed25519");
        assert_eq!(submitted.encoding, "utf-8");
    });
    click(harness.visual, NEW_BUTTON_ID);
    harness.visual.update(|window, cx| {
        assert!(picker(&root, cx).editor_is_open());
        assert!(picker(&root, cx).editor_name_focused_for_test(window, cx));
    });
    harness.visual.simulate_input("Discard me");
    click(harness.visual, EDITOR_CANCEL_ID);
    harness.visual.update(|window, cx| {
        let picker = picker(&root, cx);
        assert!(!picker.editor_is_open(), "Cancel must return to the list");
        assert!(picker.is_open());
        assert_eq!(picker.selected_profile_id(), Some("saved-new"));
        assert!(picker.list_focus_for_test().is_focused(window));
    });
    click(harness.visual, NEW_BUTTON_ID);
    harness.visual.update(|window, cx| {
        assert!(picker(&root, cx).editor_is_open());
        assert!(picker(&root, cx).editor_name_focused_for_test(window, cx));
    });
    harness.visual.simulate_keystrokes("escape");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(!picker.editor_is_open(), "Escape must return to the list");
        assert!(picker.is_open());
        assert_eq!(picker.selected_profile_id(), Some("saved-new"));
        assert!(picker.list_focus_for_test().is_focused(window));
    });
    harness.visual.simulate_keystrokes("escape");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(
            !picker(&root, cx).is_open(),
            "Escape in the list leaves the picker"
        );
    });
}

#[gpui_kit::test]
fn editing_keeps_the_id_and_unrelated_fields(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(
                Ok(vec![
                    summary("alpha", "Alpha", 22),
                    summary("edit-me", "Edit Me", 2222),
                ]),
                cx,
            );
            picker.set_editor_load_for_test(Ok(ProfileDraft {
                id: Some("edit-me".to_string()),
                name: "Edit Me".to_string(),
                host: "old.example".to_string(),
                port: "2222".to_string(),
                username: "alice".to_string(),
                auth: AuthKind::Key,
                key_path: "~/.ssh/id_ed25519".to_string(),
                group_path: "Prod / Web".to_string(),
                group_changed: false,
                ..ProfileDraft::default()
            }));
            picker.set_editor_save_for_test(Ok("edit-me".to_string()));
        });
    });
    open_picker(&mut harness);
    click(harness.visual, SECOND_ROW);
    click(harness.visual, EDIT_BUTTON_ID);
    harness.visual.update(|window, cx| {
        let picker = picker(&root, cx);
        assert!(picker.editor_is_open());
        assert!(picker.editor_name_focused_for_test(window, cx));
        assert_eq!(picker.editor_id_for_test(), Some("edit-me"));
        let values = picker.editor_values_for_test(cx).expect("editor values");
        assert_eq!(values.name, "Edit Me");
        assert_eq!(values.host, "old.example");
        assert_eq!(values.port, "2222");
        assert_eq!(values.username, "alice");
        assert_eq!(values.auth, AuthKind::Key);
        assert_eq!(values.key_path, "~/.ssh/id_ed25519");
        assert_eq!(values.group_path, "Prod / Web");
        assert!(!values.group_changed);
    });
    // List navigation keys belong to the text field while the editor is open.
    harness.visual.simulate_keystrokes("up");
    harness.visual.simulate_keystrokes("home");
    harness.visual.simulate_keystrokes("end");
    harness.visual.update(|_, cx| {
        assert_eq!(picker(&root, cx).selected_profile_id(), Some("edit-me"));
    });
    harness.visual.simulate_input(" Updated");
    harness.visual.update(|_, cx| {
        let picker = picker(&root, cx);
        let values = picker.editor_values_for_test(cx).expect("editor values");
        assert_eq!(values.name, "Edit Me Updated");
        assert_eq!(values.host, "old.example");
        assert_eq!(values.port, "2222");
        assert_eq!(values.username, "alice");
        assert_eq!(values.auth, AuthKind::Key);
        assert_eq!(values.key_path, "~/.ssh/id_ed25519");
        assert_eq!(values.group_path, "Prod / Web");
        assert!(!values.group_changed);
        let draft = build_draft(Some("edit-me".to_string()), values);
        assert_eq!(draft.id.as_deref(), Some("edit-me"));
        assert_eq!(draft.host, "old.example");
        assert_eq!(draft.port, "2222");
        assert_eq!(draft.username, "alice");
        assert!(matches!(draft.auth, AuthKind::Key));
        assert_eq!(draft.key_path, "~/.ssh/id_ed25519");
        assert_eq!(draft.group_path, "Prod / Web");
        assert!(!draft.group_changed);
    });
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(
                Ok(vec![
                    summary("alpha", "Alpha", 22),
                    summary("edit-me", "Edit Me Updated", 2222),
                ]),
                cx,
            );
        });
    });
    click(harness.visual, EDITOR_SAVE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(!picker.editor_is_open());
        assert_eq!(picker.selected_profile_id(), Some("edit-me"));
        assert_eq!(picker.profiles()[1].name, "Edit Me Updated");
    });
}

#[gpui_kit::test]
fn a_save_without_a_host_or_user_stays_in_the_editor(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(Vec::new()), cx);
            picker.set_editor_save_for_test(Ok("never-saved".to_string()));
        });
    });
    open_picker(&mut harness);
    click(harness.visual, EMPTY_NEW_BUTTON_ID);
    click(harness.visual, EDITOR_SAVE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(picker.editor_is_open(), "validation must not save");
        assert!(picker.editor_error_for_test().is_some());
        assert!(!picker.editor_name_focused_for_test(window, cx));
    });
    focus_field(&mut harness, EditorField::Host);
    harness.visual.simulate_input("example.com");
    click(harness.visual, EDITOR_SAVE_ID);
    harness.visual.update(|_, cx| {
        let picker = picker(&root, cx);
        assert!(picker.editor_is_open(), "the user name is still required");
        assert!(picker.editor_error_for_test().is_some());
    });
    focus_field(&mut harness, EditorField::Username);
    harness.visual.simulate_input("deploy");
    retype(&mut harness, EditorField::Port, "22", "abc");
    click(harness.visual, EDITOR_SAVE_ID);
    harness.visual.update(|_, cx| {
        let picker = picker(&root, cx);
        assert!(picker.editor_is_open(), "an invalid port must not save");
        assert!(picker.editor_error_for_test().is_some());
    });
}

#[gpui_kit::test]
fn the_four_auth_methods_show_their_own_fields(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(Vec::new()), cx);
        });
    });
    open_picker(&mut harness);
    click(harness.visual, EMPTY_NEW_BUTTON_ID);

    // Password is the default, and it is the only method showing a password.
    assert!(is_laid_out(harness.visual, EDITOR_PASSWORD_ID));
    assert!(is_laid_out(harness.visual, EDITOR_REMEMBER_PASSWORD_ID));
    assert!(!is_laid_out(harness.visual, EDITOR_KEY_PATH_ID));
    assert!(!is_laid_out(harness.visual, EDITOR_AGENT_HINT_ID));
    assert_eq!(editor_values(&harness).auth, AuthKind::Password);

    click(harness.visual, EDITOR_AUTH_KEY_ID);
    assert!(is_laid_out(harness.visual, EDITOR_KEY_PATH_ID));
    assert!(is_laid_out(harness.visual, EDITOR_KEY_PASSPHRASE_ID));
    assert!(is_laid_out(harness.visual, EDITOR_CERTIFICATE_PATH_ID));
    assert!(!is_laid_out(harness.visual, EDITOR_PASSWORD_ID));
    assert_eq!(editor_values(&harness).auth, AuthKind::Key);
    assert_eq!(
        sudo_placeholder(&harness),
        "Optional",
        "a key login has no login password sudo could reuse"
    );
    assert!(
        !is_laid_out(harness.visual, EDITOR_REMEMBER_PASSWORD_ID),
        "a key login with no password hop has nothing to remember"
    );

    click(harness.visual, EDITOR_AUTH_AGENT_ID);
    assert!(is_laid_out(harness.visual, EDITOR_AGENT_HINT_ID));
    assert!(!is_laid_out(harness.visual, EDITOR_KEY_PATH_ID));
    assert!(!is_laid_out(harness.visual, EDITOR_PASSWORD_ID));
    assert_eq!(editor_values(&harness).auth, AuthKind::Agent);

    click(harness.visual, EDITOR_AUTH_INTERACTIVE_ID);
    assert!(is_laid_out(harness.visual, EDITOR_INTERACTIVE_HINT_ID));
    assert_eq!(editor_values(&harness).auth, AuthKind::Interactive);

    click(harness.visual, EDITOR_AUTH_PASSWORD_ID);
    assert!(is_laid_out(harness.visual, EDITOR_PASSWORD_ID));
    assert!(!is_laid_out(harness.visual, EDITOR_AGENT_HINT_ID));
    assert_eq!(editor_values(&harness).auth, AuthKind::Password);
    assert_eq!(editor_draft(&harness).auth, AuthKind::Password);
    assert_eq!(
        sudo_placeholder(&harness),
        "Optional, the login password is used if empty"
    );

    // A save submits the method that is selected.
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, _| {
            picker.set_editor_save_for_test(Ok("saved-auth".to_string()));
        });
    });
    focus_field(&mut harness, EditorField::Host);
    harness.visual.simulate_input("prod.example.com");
    focus_field(&mut harness, EditorField::Username);
    harness.visual.simulate_input("deploy");
    click(harness.visual, EDITOR_AUTH_AGENT_ID);
    click(harness.visual, EDITOR_SAVE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(!picker.editor_is_open(), "the valid form saves");
        let submitted = picker.submitted_editor_draft_for_test().expect("draft");
        assert_eq!(submitted.auth, AuthKind::Agent);
        assert!(submitted.key_path.is_empty());
    });
}

#[gpui_kit::test]
fn a_saved_password_is_shown_and_ignored_once_a_new_one_is_typed(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(vec![summary("saved", "Saved", 22)]), cx);
            picker.set_editor_load_for_test(Ok(ProfileDraft {
                id: Some("saved".to_string()),
                name: "Saved".to_string(),
                host: "host.example".to_string(),
                port: "22".to_string(),
                username: "deploy".to_string(),
                remember_password: true,
                saved_password_available: true,
                ..ProfileDraft::default()
            }));
            picker.set_editor_save_for_test(Ok("saved".to_string()));
        });
    });
    open_picker(&mut harness);
    click(harness.visual, FIRST_ROW);
    click(harness.visual, EDIT_BUTTON_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(picker.editor_is_open());
    });
    // The vault holds a password, so the field says so and quotes it.
    assert!(is_laid_out(harness.visual, EDITOR_SAVED_PASSWORD_ID));
    assert!(is_laid_out(harness.visual, EDITOR_SAVED_PASSWORD_HINT_ID));
    assert_eq!(
        password_placeholder(&harness),
        "Saved password will be used"
    );
    let values = editor_values(&harness);
    assert!(values.remember_password);
    assert!(
        !values.ignore_saved_password,
        "an untouched field keeps using the saved password"
    );

    // Typing a new password replaces the saved one on the next connection.
    focus_field(&mut harness, EditorField::Password);
    harness.visual.simulate_input("swordfish");
    let values = editor_values(&harness);
    assert_eq!(values.password, "swordfish");
    assert!(values.ignore_saved_password);
    assert_eq!(editor_draft(&harness).password, "swordfish");
    assert!(
        !is_laid_out(harness.visual, EDITOR_SAVED_PASSWORD_ID),
        "a typed password hides the saved badge at once"
    );
    assert!(!is_laid_out(harness.visual, EDITOR_SAVED_PASSWORD_HINT_ID));

    // Turning remembering off keeps the typed password out of the vault.
    click(harness.visual, EDITOR_REMEMBER_PASSWORD_ID);
    let values = editor_values(&harness);
    assert!(!values.remember_password);
    assert!(values.ignore_saved_password);
    let draft = editor_draft(&harness);
    assert!(!draft.remember_password);
    assert!(draft.ignore_saved_password);
    assert!(
        !is_laid_out(harness.visual, EDITOR_SAVED_PASSWORD_ID),
        "remembering off stops claiming the stored password is used"
    );

    // Clearing the field while remembering is off no longer asks for a new
    // password, but it still skips the saved one.
    focus_field(&mut harness, EditorField::Password);
    for _ in 0.."swordfish".len() {
        harness.visual.simulate_keystrokes("backspace");
    }
    let values = editor_values(&harness);
    assert!(values.password.is_empty());
    assert!(values.ignore_saved_password);
    assert!(!is_laid_out(harness.visual, EDITOR_SAVED_PASSWORD_ID));

    click(harness.visual, EDITOR_REMEMBER_PASSWORD_ID);
    let values = editor_values(&harness);
    assert!(values.remember_password);
    assert!(
        !values.ignore_saved_password,
        "an empty field with remembering on uses the saved password again"
    );
    assert!(
        is_laid_out(harness.visual, EDITOR_SAVED_PASSWORD_ID),
        "the empty field and remembering on show the stored password again"
    );
    assert!(is_laid_out(harness.visual, EDITOR_SAVED_PASSWORD_HINT_ID));
}

#[gpui_kit::test]
fn key_sign_in_collects_a_path_a_passphrase_and_a_certificate(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(Vec::new()), cx);
            picker.set_editor_save_for_test(Ok("key-saved".to_string()));
        });
    });
    open_picker(&mut harness);
    click(harness.visual, EMPTY_NEW_BUTTON_ID);
    click(harness.visual, EDITOR_AUTH_KEY_ID);
    focus_field(&mut harness, EditorField::Host);
    harness.visual.simulate_input("prod.example.com");
    focus_field(&mut harness, EditorField::Username);
    harness.visual.simulate_input("deploy");
    focus_field(&mut harness, EditorField::KeyPath);
    harness.visual.simulate_input("~/.ssh/id_ed25519");
    focus_field(&mut harness, EditorField::KeyPassphrase);
    harness.visual.simulate_input("open sesame");
    focus_field(&mut harness, EditorField::CertificatePath);
    harness.visual.simulate_input("~/.ssh/id_ed25519-cert.pub");
    assert!(is_laid_out(harness.visual, EDITOR_CERTIFICATE_PATH_HINT_ID));
    assert!(
        is_laid_out(harness.visual, EDITOR_BROWSE_KEY_ID),
        "the key path offers the native picker"
    );
    assert!(
        is_laid_out(harness.visual, EDITOR_BROWSE_CERTIFICATE_ID),
        "the certificate offers the native picker"
    );

    let values = editor_values(&harness);
    assert_eq!(values.auth, AuthKind::Key);
    assert_eq!(values.key_path, "~/.ssh/id_ed25519");
    assert_eq!(values.key_passphrase, "open sesame");
    assert_eq!(values.certificate_path, "~/.ssh/id_ed25519-cert.pub");

    click(harness.visual, EDITOR_SAVE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(!picker.editor_is_open(), "the complete key form saves");
        let submitted = picker.submitted_editor_draft_for_test().expect("draft");
        assert_eq!(submitted.auth, AuthKind::Key);
        assert_eq!(submitted.key_path, "~/.ssh/id_ed25519");
        assert_eq!(submitted.key_passphrase, "open sesame");
        assert_eq!(submitted.certificate_path, "~/.ssh/id_ed25519-cert.pub");
    });
}

#[gpui_kit::test]
fn a_key_save_needs_a_key_path(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(Vec::new()), cx);
            picker.set_editor_save_for_test(Ok("never-saved".to_string()));
        });
    });
    open_picker(&mut harness);
    click(harness.visual, EMPTY_NEW_BUTTON_ID);
    click(harness.visual, EDITOR_AUTH_KEY_ID);
    focus_field(&mut harness, EditorField::Host);
    harness.visual.simulate_input("prod.example.com");
    focus_field(&mut harness, EditorField::Username);
    harness.visual.simulate_input("deploy");
    click(harness.visual, EDITOR_SAVE_ID);
    harness.visual.update(|window, cx| {
        let picker = picker(&root, cx);
        assert!(picker.editor_is_open(), "the key path is still required");
        assert!(picker.editor_error_for_test().is_some());
        assert!(!picker.editor_name_focused_for_test(window, cx));
    });
}

#[gpui_kit::test]
fn agent_forward_and_sudo_autofill_follow_their_switches(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(Vec::new()), cx);
        });
    });
    open_picker(&mut harness);
    click(harness.visual, EMPTY_NEW_BUTTON_ID);
    assert!(is_laid_out(harness.visual, EDITOR_AGENT_FORWARD_ID));
    assert!(!editor_values(&harness).agent_forward);
    click(harness.visual, EDITOR_AGENT_FORWARD_ID);
    assert!(editor_values(&harness).agent_forward);
    assert!(editor_draft(&harness).agent_forward);

    // Sudo autofill starts on, so its password field is offered. The box sits
    // below the first screen of the scrolling body.
    scroll_body(&mut harness, 300.0);
    assert!(is_laid_out(harness.visual, EDITOR_SUDO_AUTOFILL_ID));
    assert!(is_laid_out(harness.visual, EDITOR_SUDO_PASSWORD_ID));
    assert_eq!(
        sudo_placeholder(&harness),
        "Optional, the login password is used if empty",
        "a password login can reuse its password for sudo"
    );
    focus_field(&mut harness, EditorField::SudoPassword);
    harness.visual.simulate_input("hunter2");
    assert_eq!(editor_values(&harness).sudo_password, "hunter2");
    assert_eq!(editor_draft(&harness).sudo_password, "hunter2");

    // Turning the switch off hides the field but keeps the typed password for
    // the next time it is turned on.
    click(harness.visual, EDITOR_SUDO_AUTOFILL_ID);
    assert!(!editor_values(&harness).sudo_autofill);
    assert!(!is_laid_out(harness.visual, EDITOR_SUDO_PASSWORD_ID));
    click(harness.visual, EDITOR_SUDO_AUTOFILL_ID);
    assert!(editor_values(&harness).sudo_autofill);
    assert_eq!(editor_values(&harness).sudo_password, "hunter2");
}

#[gpui_kit::test]
fn a_saved_sudo_password_can_be_cleared(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(vec![summary("sudo", "Sudo", 22)]), cx);
            picker.set_editor_load_for_test(Ok(ProfileDraft {
                id: Some("sudo".to_string()),
                name: "Sudo".to_string(),
                host: "host.example".to_string(),
                port: "22".to_string(),
                username: "deploy".to_string(),
                auth: AuthKind::Agent,
                sudo_autofill: true,
                saved_sudo_password_available: true,
                ..ProfileDraft::default()
            }));
            picker.set_editor_save_for_test(Ok("sudo".to_string()));
        });
    });
    open_picker(&mut harness);
    click(harness.visual, FIRST_ROW);
    click(harness.visual, EDIT_BUTTON_ID);
    scroll_body(&mut harness, 300.0);
    assert!(is_laid_out(harness.visual, EDITOR_SUDO_PASSWORD_BADGE_ID));
    assert!(is_laid_out(harness.visual, EDITOR_SUDO_PASSWORD_CLEAR_ID));
    assert_eq!(sudo_placeholder(&harness), "Saved, leave empty to keep it");
    assert!(!editor_values(&harness).clear_sudo_password);

    click(harness.visual, EDITOR_SUDO_PASSWORD_CLEAR_ID);
    let values = editor_values(&harness);
    assert!(values.clear_sudo_password);
    assert!(values.sudo_password.is_empty());
    assert!(editor_draft(&harness).clear_sudo_password);
    assert!(
        !is_laid_out(harness.visual, EDITOR_SUDO_PASSWORD_BADGE_ID),
        "a password marked for removal is no longer shown as saved"
    );
    assert_eq!(sudo_placeholder(&harness), "Optional");
    assert!(is_laid_out(harness.visual, EDITOR_SUDO_HINT_ID));

    // Typing a new sudo password unmarks the removal at once, so the field
    // shows the stored password again and its hint explains it.
    assert!(clear_sudo_password_flag(&harness));
    focus_field(&mut harness, EditorField::SudoPassword);
    harness.visual.simulate_input("new-secret");
    let values = editor_values(&harness);
    assert!(!values.clear_sudo_password);
    assert_eq!(values.sudo_password, "new-secret");
    assert!(
        !clear_sudo_password_flag(&harness),
        "typing a replacement clears the removal immediately"
    );
    assert!(
        is_laid_out(harness.visual, EDITOR_SUDO_PASSWORD_BADGE_ID),
        "a typed replacement keeps the stored password available"
    );
    assert_eq!(sudo_placeholder(&harness), "Saved, leave empty to keep it");
}

#[gpui_kit::test]
fn keepalive_and_encoding_are_editable_and_saved(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(Vec::new()), cx);
            picker.set_editor_save_for_test(Ok("tuned".to_string()));
        });
    });
    open_picker(&mut harness);
    click(harness.visual, EMPTY_NEW_BUTTON_ID);
    assert!(is_laid_out(harness.visual, EDITOR_KEEPALIVE_INTERVAL_ID));
    assert!(is_laid_out(harness.visual, EDITOR_KEEPALIVE_COUNT_ID));
    assert!(is_laid_out(harness.visual, EDITOR_KEEPALIVE_DESC_ID));
    assert!(is_laid_out(harness.visual, EDITOR_ENCODING_ID));
    assert!(is_laid_out(harness.visual, EDITOR_ENCODING_DESC_ID));
    assert_eq!(editor_values(&harness).keepalive_interval_secs, "15");
    assert_eq!(editor_values(&harness).keepalive_count_max, "3");
    assert_eq!(editor_values(&harness).encoding, "utf-8");

    retype(&mut harness, EditorField::KeepaliveInterval, "15", "30");
    retype(&mut harness, EditorField::KeepaliveCount, "3", "5");
    assert_eq!(editor_values(&harness).keepalive_interval_secs, "30");
    assert_eq!(editor_values(&harness).keepalive_count_max, "5");

    scroll_body(&mut harness, 300.0);
    click(harness.visual, selector(encoding_option_id("gbk")));
    assert_eq!(editor_values(&harness).encoding, "gbk");
    assert_eq!(editor_draft(&harness).encoding, "gbk");

    focus_field(&mut harness, EditorField::Host);
    harness.visual.simulate_input("prod.example.com");
    focus_field(&mut harness, EditorField::Username);
    harness.visual.simulate_input("deploy");
    click(harness.visual, EDITOR_SAVE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(!picker.editor_is_open());
        let submitted = picker.submitted_editor_draft_for_test().expect("draft");
        assert_eq!(submitted.keepalive_interval_secs, "30");
        assert_eq!(submitted.keepalive_count_max, "5");
        assert_eq!(submitted.encoding, "gbk");
    });
}

#[gpui_kit::test]
fn loading_a_profile_keeps_the_options_this_form_does_not_show(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    let hop = JumpHostDraft {
        id: "jump-1".to_string(),
        host: "bastion.example.com".to_string(),
        port: "22".to_string(),
        username: "jump".to_string(),
        ..JumpHostDraft::default()
    };
    let tab_icon = TabIconStyle {
        icon: Some("server".to_string()),
        color: Some("#ff0000".to_string()),
    };
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(vec![summary("kept", "Kept", 22)]), cx);
            picker.set_editor_load_for_test(Ok(ProfileDraft {
                id: Some("kept".to_string()),
                name: "Kept".to_string(),
                host: "host.example".to_string(),
                port: "22".to_string(),
                username: "deploy".to_string(),
                auth: AuthKind::Agent,
                use_jump_host: true,
                jump_hosts: vec![hop.clone()],
                proxy: ProxyChoice::Direct,
                terminal_theme: "midnight".to_string(),
                highlight_set: "ops".to_string(),
                login_script: "cd /srv/app".to_string(),
                ssh_shell_integration: Some(false),
                session_log: Some("always".to_string()),
                sftp_start_directory: Some("terminal".to_string()),
                tab_icon: Some(tab_icon.clone()),
                group_path: "Prod / Web".to_string(),
                group_changed: false,
                ..ProfileDraft::default()
            }));
            picker.set_editor_save_for_test(Ok("kept".to_string()));
        });
    });
    open_picker(&mut harness);
    click(harness.visual, FIRST_ROW);
    click(harness.visual, EDIT_BUTTON_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(picker.editor_is_open());
        assert_eq!(picker.editor_error_for_test(), None);
    });

    // The form only changes the endpoint, so every other loaded field crosses
    // over unchanged, including the jump hosts it shows as editable rows.
    let before = editor_draft(&harness);
    assert!(before.use_jump_host);
    assert_eq!(before.jump_hosts, vec![hop.clone()]);
    assert_eq!(before.proxy, ProxyChoice::Direct);
    assert_eq!(before.terminal_theme, "midnight");
    assert_eq!(before.highlight_set, "ops");
    assert_eq!(before.login_script, "cd /srv/app");
    assert_eq!(before.ssh_shell_integration, Some(false));
    assert_eq!(before.session_log.as_deref(), Some("always"));
    assert_eq!(before.sftp_start_directory.as_deref(), Some("terminal"));
    assert_eq!(before.tab_icon, Some(tab_icon.clone()));
    assert_eq!(before.group_path, "Prod / Web");
    assert!(!before.group_changed);

    focus_field(&mut harness, EditorField::Host);
    harness.visual.simulate_input(".eu");
    click(harness.visual, EDITOR_SAVE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(!picker.editor_is_open(), "an agent profile still saves");
        let submitted = picker.submitted_editor_draft_for_test().expect("draft");
        assert_eq!(submitted.host, "host.example.eu");
        assert_eq!(submitted.auth, AuthKind::Agent);
        assert_eq!(submitted.id.as_deref(), Some("kept"));
        assert!(submitted.use_jump_host);
        assert_eq!(submitted.jump_hosts, vec![hop]);
        assert_eq!(submitted.proxy, ProxyChoice::Direct);
        assert_eq!(submitted.terminal_theme, "midnight");
        assert_eq!(submitted.highlight_set, "ops");
        assert_eq!(submitted.login_script, "cd /srv/app");
        assert_eq!(submitted.ssh_shell_integration, Some(false));
        assert_eq!(submitted.session_log.as_deref(), Some("always"));
        assert_eq!(submitted.sftp_start_directory.as_deref(), Some("terminal"));
        assert_eq!(submitted.tab_icon, Some(tab_icon));
        assert_eq!(submitted.group_path, "Prod / Web");
        assert!(!submitted.group_changed);
    });
}

#[test]
fn draft_building_defaults_the_port_and_copies_the_values() {
    let values = EditorValues {
        port: String::new(),
        key_path: "~/.ssh/keep".to_string(),
        group_path: "Prod / Web".to_string(),
        group_changed: true,
        ..blank_values()
    };
    assert_eq!(invalid_field(&values), None);
    let draft = build_draft(None, values);
    assert_eq!(draft.port, "22");
    assert_eq!(draft.key_path, "~/.ssh/keep");
    assert_eq!(draft.group_path, "Prod / Web");
    assert!(draft.group_changed);
    assert_eq!(draft.auth, AuthKind::Password);
    assert_eq!(draft.keepalive_interval_secs, "15");
    assert_eq!(draft.keepalive_count_max, "3");
    assert_eq!(draft.encoding, "utf-8");

    let invalid_port = EditorValues {
        port: "0".to_string(),
        ..blank_values()
    };
    assert_eq!(invalid_field(&invalid_port), Some(EditorField::Port));
    let missing_key = EditorValues {
        auth: AuthKind::Key,
        key_path: String::new(),
        ..blank_values()
    };
    assert_eq!(invalid_field(&missing_key), Some(EditorField::KeyPath));
    let broken_certificate = EditorValues {
        auth: AuthKind::Key,
        key_path: "~/.ssh/id_ed25519".to_string(),
        certificate_path: "~/.ssh/cert\n.pub".to_string(),
        ..blank_values()
    };
    assert_eq!(
        invalid_field(&broken_certificate),
        Some(EditorField::CertificatePath)
    );
    let host_with_user = EditorValues {
        host: "deploy@example.com".to_string(),
        ..blank_values()
    };
    assert_eq!(invalid_field(&host_with_user), Some(EditorField::Host));
}

#[test]
fn build_draft_writes_the_jump_hosts_and_proxy_it_was_given() {
    let base = ProfileDraft {
        id: Some("kept".to_string()),
        use_jump_host: true,
        jump_hosts: vec![JumpHostDraft {
            id: "jump-1".to_string(),
            host: "bastion.example.com".to_string(),
            ..JumpHostDraft::default()
        }],
        proxy: ProxyChoice::Direct,
        ..ProfileDraft::default()
    };
    let draft = build_draft(
        Some("kept".to_string()),
        EditorValues {
            name: "Renamed".to_string(),
            password: "typed".to_string(),
            remember_password: true,
            use_jump_host: true,
            jump_hosts: base.jump_hosts.clone(),
            proxy: ProxyChoice::Direct,
            keepalive_interval_secs: "30".to_string(),
            encoding: "gbk".to_string(),
            terminal_theme: "ocean".to_string(),
            highlight_set: "off".to_string(),
            login_script: "cd /srv".to_string(),
            session_log: Some("never".to_string()),
            ..blank_values()
        },
    );
    assert_eq!(draft.name, "Renamed");
    assert_eq!(draft.password, "typed");
    assert!(draft.remember_password);
    assert_eq!(draft.keepalive_interval_secs, "30");
    assert_eq!(draft.encoding, "gbk");
    assert!(draft.use_jump_host);
    assert_eq!(draft.jump_hosts, base.jump_hosts);
    assert_eq!(draft.proxy, ProxyChoice::Direct);
    // The session block is part of the form now, so it writes its own values.
    assert_eq!(draft.terminal_theme, "ocean");
    assert_eq!(draft.highlight_set, "off");
    assert_eq!(draft.login_script, "cd /srv");
    assert_eq!(draft.session_log.as_deref(), Some("never"));
}

#[test]
fn an_untouched_group_is_told_apart_from_one_the_user_changed() {
    assert!(!group_path_changed("", ""));
    assert!(!group_path_changed(" Prod /Web ", "Prod / Web"));
    assert!(group_path_changed("", "Prod / Web"));
    assert!(group_path_changed("Prod / API", "Prod / Web"));
}

#[gpui_kit::test]
fn the_launcher_new_connection_opens_a_filled_editor_without_saving(cx: &mut TestAppContext) {
    let harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(Vec::new()), cx);
        });
    });
    let query = format!("{}@db.internal:2222", "deploy");
    let draft = draft_profile_from_input(&query, &[]).expect("the launcher parses the endpoint");
    let tabs = harness.visual.update(|_, cx| root.read(cx).tabs.len());

    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.open_new_saved_connection(Some(draft), window, cx);
        });
    });
    harness.visual.run_until_parked();

    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(picker.is_open(), "the picker hosts the form");
        assert!(
            picker.editor_is_open(),
            "New connection opens the form at once"
        );
        assert_eq!(
            picker.editor_id_for_test(),
            None,
            "the form can only create a profile"
        );
        assert!(picker.editor_name_focused_for_test(window, cx));
        assert_eq!(
            root.read(cx).tabs.len(),
            tabs,
            "opening the form must not dial"
        );
        assert!(
            picker.profiles().is_empty(),
            "opening the form must not save"
        );
        let values = picker.editor_values_for_test(cx).expect("editor values");
        assert_eq!(values.name, query);
        assert_eq!(values.host, "db.internal");
        assert_eq!(values.port, "2222");
        assert_eq!(values.username, "deploy");
        assert!(!values.group_changed);
    });
}

#[gpui_kit::test]
fn the_launcher_new_connection_opens_a_blank_editor_for_unparsed_text(cx: &mut TestAppContext) {
    let harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(Vec::new()), cx);
        });
    });
    let draft = draft_profile_from_input("prod db", &[]);
    assert!(
        draft.is_none(),
        "the launcher still offers the row for unparsed text"
    );

    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.open_new_saved_connection(draft, window, cx);
        });
    });
    harness.visual.run_until_parked();

    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(picker.is_open());
        assert!(picker.editor_is_open());
        assert!(picker.editor_name_focused_for_test(window, cx));
        let values = picker.editor_values_for_test(cx).expect("editor values");
        assert_eq!(values.name, "");
        assert_eq!(values.host, "");
        assert_eq!(values.username, "");
        assert_eq!(
            values.port, "22",
            "an unparsed query keeps the default port"
        );
    });
}

#[gpui_kit::test]
fn duplicating_a_profile_loads_a_copy_that_saves_as_new(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(vec![summary("source", "Alpha", 2222)]), cx);
            picker.set_editor_load_for_test(Ok(ProfileDraft {
                id: Some("source".to_string()),
                name: "Alpha".to_string(),
                host: "alpha.example".to_string(),
                port: "2222".to_string(),
                username: "alice".to_string(),
                auth: AuthKind::Key,
                key_path: "~/.ssh/id_ed25519".to_string(),
                group_path: "Prod / Web".to_string(),
                group_changed: false,
                saved_password_available: true,
                saved_sudo_password_available: true,
                use_jump_host: true,
                jump_hosts: vec![JumpHostDraft {
                    id: "hop-1".to_string(),
                    host: "bastion.example".to_string(),
                    username: "jump".to_string(),
                    saved_password_available: true,
                    ..JumpHostDraft::default()
                }],
                ..ProfileDraft::default()
            }));
            picker.set_editor_save_for_test(Ok("copy-of-alpha".to_string()));
        });
    });
    open_picker(&mut harness);
    click(harness.visual, FIRST_ROW);
    let duplicate = selector(format!("{ROW_DUPLICATE_PREFIX}0"));
    assert!(
        is_laid_out(harness.visual, duplicate),
        "the selected row offers Copy between Edit and Delete"
    );
    click(harness.visual, duplicate);
    harness.visual.update(|_, cx| {
        let picker = picker(&root, cx);
        assert!(picker.editor_is_open());
        assert!(picker.editor_duplicate_for_test());
        assert_eq!(
            picker.editor_id_for_test(),
            None,
            "a copy must not carry the source id"
        );
        let values = picker.editor_values_for_test(cx).expect("editor values");
        assert_eq!(values.name, "Copy of Alpha");
        assert_eq!(values.host, "alpha.example");
        assert_eq!(values.port, "2222");
        assert_eq!(values.username, "alice");
        assert!(matches!(values.auth, AuthKind::Key));
        assert_eq!(values.key_path, "~/.ssh/id_ed25519");
        assert_eq!(values.group_path, "Prod / Web");
        assert!(values.group_changed, "the copy keeps the source group");
        assert!(!values.saved_password_available);
        assert!(!values.saved_sudo_password_available);
        assert!(!values.ignore_saved_password);
        assert!(!values.clear_sudo_password);
        assert_eq!(values.jump_hosts.len(), 1);
        assert!(!values.jump_hosts[0].saved_password_available);
    });
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(
                Ok(vec![
                    summary("source", "Alpha", 2222),
                    summary("copy-of-alpha", "Copy of Alpha", 2222),
                ]),
                cx,
            );
        });
    });
    click(harness.visual, EDITOR_SAVE_ID);
    harness.visual.update(|_, cx| {
        let picker = picker(&root, cx);
        assert!(!picker.editor_is_open());
        let submitted = picker.submitted_editor_draft_for_test().expect("draft");
        assert_eq!(
            submitted.id, None,
            "a saved copy must never overwrite the source"
        );
        assert_eq!(submitted.name, "Copy of Alpha");
        assert_eq!(submitted.group_path, "Prod / Web");
        assert!(submitted.group_changed);
        assert_eq!(picker.selected_profile_id(), Some("copy-of-alpha"));
    });
}

#[gpui_kit::test]
fn save_and_connect_saves_a_new_profile_then_opens_it(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(Vec::new()), cx);
            picker.set_editor_save_for_test(Ok("fresh".to_string()));
            picker.set_profile_open_for_test(Ok(()));
        });
    });
    open_picker(&mut harness);
    click(harness.visual, EMPTY_NEW_BUTTON_ID);
    focus_field(&mut harness, EditorField::Host);
    harness.visual.simulate_input("fresh.example");
    focus_field(&mut harness, EditorField::Username);
    harness.visual.simulate_input("deploy");
    assert!(
        is_laid_out(harness.visual, EDITOR_SAVE_AND_CONNECT_ID),
        "a new profile also offers Save & Connect"
    );
    click(harness.visual, EDITOR_SAVE_AND_CONNECT_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(!picker.editor_is_open());
        assert!(
            picker.last_opened_profile_for_test() == Some("fresh"),
            "Save & Connect opens the id the save returned"
        );
        assert!(!picker.is_open(), "a successful open dismisses the picker");
        let submitted = picker.submitted_editor_draft_for_test().expect("draft");
        assert_eq!(submitted.id, None);
        assert_eq!(submitted.name, "");
    });
}

#[gpui_kit::test]
fn existing_groups_are_offered_under_the_group_field(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    let mut prod = summary("prod", "Prod Box", 22);
    prod.group_path = Some("Prod / Web".to_string());
    let mut ops = summary("ops", "Ops Box", 22);
    ops.group_path = Some("Ops".to_string());
    let mut testing = summary("testing", "Test Box", 22);
    testing.group_path = Some("Testing".to_string());
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(vec![prod, ops, testing]), cx);
        });
    });
    open_picker(&mut harness);
    click(harness.visual, NEW_BUTTON_ID);
    let first = selector(format!("{EDITOR_GROUP_OPTION_PREFIX}0"));
    let second = selector(format!("{EDITOR_GROUP_OPTION_PREFIX}1"));
    let third = selector(format!("{EDITOR_GROUP_OPTION_PREFIX}2"));
    assert!(is_laid_out(harness.visual, first));
    assert!(is_laid_out(harness.visual, second));
    assert!(is_laid_out(harness.visual, third));
    click(harness.visual, first);
    harness.visual.update(|_, cx| {
        let picker = picker(&root, cx);
        let values = picker.editor_values_for_test(cx).expect("editor values");
        assert_eq!(values.group_path, "Ops");
        assert!(values.group_changed, "picking a group marks it changed");
    });
    // "Ops" is now the input, so it is no longer offered, and only groups
    // that contain "web" survive the filter.
    retype(&mut harness, EditorField::Group, "Ops", "web");
    harness.visual.update(|window, cx| window.render_frame(cx));
    let first = selector(format!("{EDITOR_GROUP_OPTION_PREFIX}0"));
    let second = selector(format!("{EDITOR_GROUP_OPTION_PREFIX}1"));
    assert!(is_laid_out(harness.visual, first));
    assert!(
        !is_laid_out(harness.visual, second),
        "the typed text filters the offered groups"
    );
    click(harness.visual, first);
    harness.visual.update(|_, cx| {
        let values = picker(&root, cx)
            .editor_values_for_test(cx)
            .expect("editor values");
        assert_eq!(values.group_path, "Prod / Web");
        assert!(values.group_changed);
    });
}

#[gpui_kit::test]
fn escape_closes_the_editor_tab_icon_hex_then_the_editor_then_the_picker(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(Vec::new()), cx);
        });
    });
    open_picker(&mut harness);
    click(harness.visual, EMPTY_NEW_BUTTON_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(picker(&root, cx).editor_is_open());
    });

    click_scrolled(&mut harness, EDITOR_TAB_ICON_TOGGLE_ID);
    assert!(is_laid_out(harness.visual, EDITOR_TAB_ICON_PICKER_ID));
    click_tab_icon_swatch(&mut harness, "custom");
    assert!(tab_icon_hex_open(&mut harness), "the hex field opens");

    harness.visual.simulate_keystrokes("escape");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(
            picker.editor_is_open(),
            "the first Escape closes only the hex field"
        );
        assert!(picker.is_open(), "the picker stays beneath the editor");
    });
    assert!(!tab_icon_hex_open(&mut harness), "the hex field closes");

    harness.visual.simulate_keystrokes("escape");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(
            !picker.editor_is_open(),
            "the second Escape closes the editor"
        );
        assert!(picker.is_open(), "the saved connections list stays open");
    });

    harness.visual.simulate_keystrokes("escape");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(
            !picker(&root, cx).is_open(),
            "the third Escape closes the saved connections picker"
        );
    });
}

impl SavedConnectionsUi {
    #[cfg(test)]
    pub(super) fn set_editor_load_for_test(&mut self, result: Result<ProfileDraft, String>) {
        self.injected_editor_load = Some(result);
    }

    #[cfg(test)]
    pub(super) fn set_editor_save_for_test(&mut self, result: Result<String, String>) {
        self.injected_editor_save = Some(result);
    }

    /// Answers the next saved-profile open instead of loading and dialling it.
    #[cfg(test)]
    pub(in crate::app::window) fn set_profile_open_for_test(&mut self, result: Result<(), String>) {
        self.injected_profile_open = Some(result);
    }

    /// The saved id the picker last asked the workspace to open.
    #[cfg(test)]
    pub(in crate::app::window) fn last_opened_profile_for_test(&self) -> Option<&str> {
        self.last_opened_profile.as_deref()
    }

    #[cfg(test)]
    pub(in crate::app::window) fn editor_is_open(&self) -> bool {
        self.editor.is_some()
    }

    #[cfg(test)]
    pub(crate) fn editor_id_for_test(&self) -> Option<&str> {
        self.editor.as_ref().and_then(|editor| editor.id.as_deref())
    }

    /// Whether the open form is a copy that can only create a profile.
    #[cfg(test)]
    pub(super) fn editor_duplicate_for_test(&self) -> bool {
        self.editor.as_ref().is_some_and(|editor| editor.duplicate)
    }

    #[cfg(test)]
    pub(in crate::app::window) fn editor_values_for_test(&self, cx: &App) -> Option<EditorValues> {
        self.editor.as_ref().map(|editor| editor.values(cx))
    }

    /// The draft Save would write, so a test can check what an edit keeps.
    #[cfg(test)]
    pub(super) fn editor_draft_for_test(&self, cx: &App) -> Option<ProfileDraft> {
        let editor = self.editor.as_ref()?;
        Some(build_draft(editor.id.clone(), editor.values(cx)))
    }

    #[cfg(test)]
    pub(super) fn focus_editor_field_for_test(
        &mut self,
        field: EditorField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = self.editor.as_ref() {
            editor.focus(field, window, cx);
        }
    }

    #[cfg(test)]
    pub(in crate::app::window) fn editor_name_focused_for_test(
        &self,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.editor.as_ref().is_some_and(|editor| {
            editor
                .name
                .read(cx)
                .presentation()
                .focus_handle()
                .is_focused(window)
        })
    }

    #[cfg(test)]
    pub(super) fn editor_error_for_test(&self) -> Option<&str> {
        self.editor
            .as_ref()
            .and_then(|editor| editor.error.as_deref())
    }

    #[cfg(test)]
    pub(super) fn editor_clear_sudo_password_for_test(&self) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|editor| editor.clear_sudo_password)
    }

    #[cfg(test)]
    pub(in crate::app::window) fn submitted_editor_draft_for_test(&self) -> Option<&ProfileDraft> {
        self.submitted_editor_draft.as_ref()
    }

    /// Scrolls the body, so a test can reach the fields below the first screen.
    #[cfg(test)]
    pub(super) fn scroll_editor_body_for_test(&mut self, offset: f32, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_ref() else {
            return;
        };
        editor.body_scroll.set_offset(point(px(0.0), px(offset)));
        cx.notify();
    }
}
