//! Regressions for the editor's jump-host chain and proxy picker.

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{App, Entity, MouseButton, TestAppContext, VisualTestContext, point, px};
use tterm_core::config::AppConfig;
use tterm_core::profiles::launch::SavedSshProfileSummary;
use tterm_core::proxy::{ProxyChoice, ProxyKind, ProxyServer};

use super::super::profile::{AuthKind, JumpHostDraft, JumpHostErrorField, ProfileDraft};
use super::super::{
    EDIT_BUTTON_ID, EDITOR_AUTH_KEY_ID, EDITOR_SAVE_ID, EMPTY_NEW_BUTTON_ID, OPEN_BUTTON_ID,
    SavedConnectionsUi,
};
use super::EDITOR_REMEMBER_PASSWORD_ID;
use super::jump_hosts::{
    JUMP_HOST_ADD_ID, JUMP_HOST_CLEAR_CANCEL_ID, JUMP_HOST_CLEAR_CONFIRM_ID, JUMP_HOST_CLEAR_ID,
    JUMP_HOST_CLEAR_PANEL_ID, JUMP_HOST_ROUTE_ID, JUMP_HOSTS_TOGGLE_ID, jump_host_field_id,
    jump_host_source_id,
};
use super::proxy::{PROXY_DEFAULT_ID, PROXY_DELETED_HINT_ID, PROXY_DIRECT_ID, proxy_server_id};
use super::state::EditorField;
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

fn summary(id: &str, name: &str) -> SavedSshProfileSummary {
    SavedSshProfileSummary {
        id: id.to_string(),
        name: name.to_string(),
        username: Some("deploy".to_string()),
        host: Some("host.example".to_string()),
        port: Some(22),
        group_path: None,
        auth_method: None,
        use_jump_host: None,
        jump_hosts: Vec::new(),
    }
}

fn proxy(id: &str, name: &str, host: &str) -> ProxyServer {
    ProxyServer {
        id: id.to_string(),
        name: name.to_string(),
        kind: ProxyKind::Http,
        host: host.to_string(),
        port: 8080,
        username: None,
        command: None,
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
    for _ in 0..40 {
        harness.visual.update(|window, cx| window.render_frame(cx));
        let Some(bounds) = harness.visual.debug_bounds(target) else {
            // A control far below the viewport is not painted yet, so its
            // bounds do not exist. Move the body down one screen and look
            // again instead of giving up.
            harness.visual.update(|window, cx| {
                with_picker(&root, cx, |picker, _| {
                    if let Some(editor) = picker.editor.as_ref() {
                        let offset = f32::from(editor.body_scroll.offset().y);
                        editor
                            .body_scroll
                            .set_offset(point(px(0.0), px(offset + 300.0)));
                    }
                });
                window.render_frame(cx);
            });
            continue;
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
}

fn open_edited_row(harness: &mut Harness<'_>, row: &'static str) {
    open_picker(harness);
    click(harness.visual, row);
    click(harness.visual, EDIT_BUTTON_ID);
}

/// The draft Save would write from the open form.
fn editor_draft(harness: &Harness<'_>) -> ProfileDraft {
    harness.visual.read(|cx| {
        picker(&harness.root, cx)
            .editor_draft_for_test(cx)
            .expect("the editor is open")
    })
}

fn hop_hosts(harness: &Harness<'_>) -> Vec<String> {
    editor_draft(harness)
        .jump_hosts
        .iter()
        .map(|hop| hop.host.clone())
        .collect()
}

fn jump_host_count(harness: &Harness<'_>) -> usize {
    harness
        .visual
        .read(|cx| picker(&harness.root, cx).jump_host_count_for_test())
}

fn focus_jump_field(harness: &mut Harness<'_>, index: usize, field: JumpHostErrorField) {
    let root = harness.root.clone();
    harness.visual.update(|window, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.focus_jump_host_field_for_test(index, field, window, cx);
        });
    });
}

fn focus_editor_field(harness: &mut Harness<'_>, field: EditorField) {
    let root = harness.root.clone();
    harness.visual.update(|window, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.focus_editor_field_for_test(field, window, cx);
        });
    });
}

fn type_into(harness: &mut Harness<'_>, field: EditorField, text: &str) {
    focus_editor_field(harness, field);
    harness.visual.simulate_input(text);
}

fn type_hop(harness: &mut Harness<'_>, index: usize, field: JumpHostErrorField, text: &str) {
    focus_jump_field(harness, index, field);
    harness.visual.simulate_input(text);
}

fn retype_hop(harness: &mut Harness<'_>, index: usize, field: JumpHostErrorField, text: &str) {
    focus_jump_field(harness, index, field);
    for _ in 0..2 {
        harness.visual.simulate_keystrokes("backspace");
    }
    harness.visual.simulate_input(text);
}

/// Focuses a hop password, which no validation error can name.
fn focus_hop_password(harness: &mut Harness<'_>, index: usize) {
    let root = harness.root.clone();
    harness.visual.update(|window, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.focus_jump_host_password_for_test(index, window, cx);
        });
    });
}

/// What one hop's password field says while it is empty.
fn hop_password_placeholder(harness: &Harness<'_>, index: usize) -> Option<String> {
    harness
        .visual
        .read(|cx| picker(&harness.root, cx).jump_host_password_placeholder_for_test(index, cx))
}

#[gpui_kit::test]
fn the_chain_adds_moves_removes_and_keeps_hops_when_switched_off(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    open_blank_editor(&mut harness);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, _| {
            picker.set_editor_save_for_test(Ok("chain-saved".to_string()));
        });
    });

    scroll_into_view(&mut harness, JUMP_HOSTS_TOGGLE_ID);
    click(harness.visual, JUMP_HOSTS_TOGGLE_ID);
    assert_eq!(
        jump_host_count(&harness),
        1,
        "turning the chain on adds the first hop"
    );
    scroll_into_view(&mut harness, JUMP_HOST_ADD_ID);
    click(harness.visual, JUMP_HOST_ADD_ID);
    assert_eq!(jump_host_count(&harness), 2);

    type_hop(&mut harness, 0, JumpHostErrorField::Host, "bastion.example");
    type_hop(&mut harness, 0, JumpHostErrorField::Username, "jump");
    type_hop(&mut harness, 1, JumpHostErrorField::Host, "second.example");
    type_hop(&mut harness, 1, JumpHostErrorField::Username, "jump");
    assert_eq!(
        hop_hosts(&harness),
        vec!["bastion.example", "second.example"]
    );

    // Moving the second hop up puts it before the first, and down undoes it.
    let move_up = selector(jump_host_field_id(1, "move-up"));
    scroll_into_view(&mut harness, move_up);
    click(harness.visual, move_up);
    assert_eq!(
        hop_hosts(&harness),
        vec!["second.example", "bastion.example"]
    );
    let move_down = selector(jump_host_field_id(0, "move-down"));
    scroll_into_view(&mut harness, move_down);
    click(harness.visual, move_down);
    assert_eq!(
        hop_hosts(&harness),
        vec!["bastion.example", "second.example"]
    );

    let remove = selector(jump_host_field_id(1, "remove"));
    scroll_into_view(&mut harness, remove);
    click(harness.visual, remove);
    assert_eq!(jump_host_count(&harness), 1);
    assert_eq!(hop_hosts(&harness), vec!["bastion.example"]);

    // Switching the chain off keeps the row, and Save still writes it with
    // `use_jump_host` off so the chain is not lost.
    scroll_into_view(&mut harness, JUMP_HOSTS_TOGGLE_ID);
    click(harness.visual, JUMP_HOSTS_TOGGLE_ID);
    let draft = editor_draft(&harness);
    assert!(!draft.use_jump_host);
    assert_eq!(draft.jump_hosts.len(), 1);
    type_into(&mut harness, EditorField::Host, "prod.example");
    type_into(&mut harness, EditorField::Username, "deploy");
    click(harness.visual, EDITOR_SAVE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(!picker.editor_is_open(), "a valid form saves");
        let submitted = picker.submitted_editor_draft_for_test().expect("draft");
        assert!(!submitted.use_jump_host);
        assert_eq!(submitted.jump_hosts.len(), 1);
        assert_eq!(submitted.jump_hosts[0].host, "bastion.example");
        assert_eq!(submitted.jump_hosts[0].username, "jump");
    });
}

#[gpui_kit::test]
fn a_manual_hop_saves_key_fields_and_a_certificate(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    open_blank_editor(&mut harness);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, _| {
            picker.set_editor_save_for_test(Ok("key-hop".to_string()));
        });
    });
    scroll_into_view(&mut harness, JUMP_HOSTS_TOGGLE_ID);
    click(harness.visual, JUMP_HOSTS_TOGGLE_ID);
    type_hop(&mut harness, 0, JumpHostErrorField::Host, "bastion.example");
    type_hop(&mut harness, 0, JumpHostErrorField::Username, "jump");

    // The hop starts as a password login and only shows credential fields.
    let auth_key = selector(jump_host_field_id(0, "auth-key"));
    scroll_into_view(&mut harness, auth_key);
    click(harness.visual, auth_key);
    let key_path = selector(jump_host_field_id(0, "key-path"));
    let browse_key = selector(jump_host_field_id(0, "browse-key"));
    assert!(is_laid_out(harness.visual, key_path));
    assert!(is_laid_out(harness.visual, browse_key));
    type_hop(
        &mut harness,
        0,
        JumpHostErrorField::KeyPath,
        "~/.ssh/id_ed25519",
    );
    type_hop(
        &mut harness,
        0,
        JumpHostErrorField::CertificatePath,
        "~/.ssh/id_ed25519-cert.pub",
    );
    let draft = editor_draft(&harness);
    assert_eq!(draft.jump_hosts[0].auth, AuthKind::Key);
    assert_eq!(draft.jump_hosts[0].key_path, "~/.ssh/id_ed25519");
    assert_eq!(
        draft.jump_hosts[0].certificate_path,
        "~/.ssh/id_ed25519-cert.pub"
    );
    let certificate_hint = selector(jump_host_field_id(0, "certificate-hint"));
    assert!(is_laid_out(harness.visual, certificate_hint));

    type_into(&mut harness, EditorField::Host, "prod.example");
    type_into(&mut harness, EditorField::Username, "deploy");
    click(harness.visual, EDITOR_SAVE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(!picker.editor_is_open(), "the complete chain saves");
        let submitted = picker.submitted_editor_draft_for_test().expect("draft");
        assert!(submitted.use_jump_host);
        assert_eq!(submitted.jump_hosts[0].auth, AuthKind::Key);
        assert_eq!(submitted.jump_hosts[0].key_path, "~/.ssh/id_ed25519");
        assert_eq!(
            submitted.jump_hosts[0].certificate_path,
            "~/.ssh/id_ed25519-cert.pub"
        );
    });
}

#[gpui_kit::test]
fn a_bad_hop_address_and_port_focus_their_own_fields(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    open_blank_editor(&mut harness);
    let root = harness.root.clone();
    scroll_into_view(&mut harness, JUMP_HOSTS_TOGGLE_ID);
    click(harness.visual, JUMP_HOSTS_TOGGLE_ID);
    type_into(&mut harness, EditorField::Host, "prod.example");
    type_into(&mut harness, EditorField::Username, "deploy");

    click(harness.visual, EDITOR_SAVE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(picker.editor_is_open(), "an empty hop host must not save");
        let error = picker.editor_error_for_test().expect("an error");
        assert!(error.contains("Jump host #1"), "unexpected error: {error}");
        assert!(
            picker.jump_host_field_focused_for_test(0, JumpHostErrorField::Host, window, cx),
            "focus should move to the hop host"
        );
    });

    type_hop(&mut harness, 0, JumpHostErrorField::Host, "bastion.example");
    type_hop(&mut harness, 0, JumpHostErrorField::Username, "jump");
    retype_hop(&mut harness, 0, JumpHostErrorField::Port, "abc");
    click(harness.visual, EDITOR_SAVE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(picker.editor_is_open(), "an invalid hop port must not save");
        assert!(picker.editor_error_for_test().is_some());
        assert!(
            picker.jump_host_field_focused_for_test(0, JumpHostErrorField::Port, window, cx),
            "focus should move to the hop port"
        );
    });
}

#[gpui_kit::test]
fn a_hop_can_reference_a_saved_connection_but_not_itself(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(
                Ok(vec![
                    summary("alpha", "Alpha"),
                    summary("edit-me", "Edit Me"),
                ]),
                cx,
            );
            picker.set_editor_load_for_test(Ok(ProfileDraft {
                id: Some("edit-me".to_string()),
                name: "Edit Me".to_string(),
                host: "outer.example".to_string(),
                port: "22".to_string(),
                username: "deploy".to_string(),
                ..ProfileDraft::default()
            }));
            picker.set_editor_save_for_test(Ok("edit-me".to_string()));
        });
    });
    open_edited_row(&mut harness, SECOND_ROW);
    harness.visual.update(|_, cx| {
        assert_eq!(picker(&root, cx).editor_id_for_test(), Some("edit-me"));
    });
    scroll_into_view(&mut harness, JUMP_HOSTS_TOGGLE_ID);
    click(harness.visual, JUMP_HOSTS_TOGGLE_ID);

    // The connection being edited is never offered as its own hop.
    let alpha = selector(jump_host_source_id(0, "alpha"));
    scroll_into_view(&mut harness, alpha);
    assert!(is_laid_out(harness.visual, alpha));
    assert!(
        !is_laid_out(harness.visual, selector(jump_host_source_id(0, "edit-me"))),
        "a hop cannot use the connection being edited"
    );
    click(harness.visual, alpha);
    let draft = editor_draft(&harness);
    assert_eq!(draft.jump_hosts[0].profile_id, "alpha");
    assert_eq!(draft.jump_hosts[0].host, "host.example");
    assert_eq!(draft.jump_hosts[0].port, "22");
    assert_eq!(draft.jump_hosts[0].username, "deploy");
    assert!(is_laid_out(
        harness.visual,
        selector(jump_host_field_id(0, "saved-hint"))
    ));

    // Switching back to manual keeps the copied address but drops the id.
    let manual = selector(jump_host_source_id(0, ""));
    scroll_into_view(&mut harness, manual);
    click(harness.visual, manual);
    let draft = editor_draft(&harness);
    assert!(draft.jump_hosts[0].profile_id.is_empty());
    assert_eq!(draft.jump_hosts[0].host, "host.example");
}

#[gpui_kit::test]
fn a_deleted_saved_hop_keeps_its_id_and_shows_the_missing_warning(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(vec![summary("alpha", "Alpha")]), cx);
            picker.set_editor_load_for_test(Ok(ProfileDraft {
                id: Some("kept".to_string()),
                name: "Kept".to_string(),
                host: "outer.example".to_string(),
                port: "22".to_string(),
                username: "deploy".to_string(),
                use_jump_host: true,
                jump_hosts: vec![JumpHostDraft {
                    id: "jump-1".to_string(),
                    host: "gone.example".to_string(),
                    username: "jump".to_string(),
                    profile_id: "deleted-hop".to_string(),
                    ..JumpHostDraft::default()
                }],
                ..ProfileDraft::default()
            }));
        });
    });
    open_edited_row(&mut harness, FIRST_ROW);
    let missing = selector(jump_host_field_id(0, "missing"));
    scroll_into_view(&mut harness, missing);
    assert!(is_laid_out(harness.visual, missing));
    let draft = editor_draft(&harness);
    assert_eq!(draft.jump_hosts[0].profile_id, "deleted-hop");
}

#[gpui_kit::test]
fn the_proxy_offers_the_named_default_direct_and_every_saved_proxy(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    open_blank_editor(&mut harness);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_editor_proxies_for_test(
                "office",
                vec![
                    proxy("office", "Office", "10.0.0.1"),
                    proxy("gate", "Gate", "10.0.0.2"),
                ],
                cx,
            );
        });
    });
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(
            picker.proxy_default_label_for_test(cx).as_deref(),
            Some("Use the default proxy (Office)")
        );
        assert_eq!(
            picker.editor_draft_for_test(cx).expect("editor").proxy,
            ProxyChoice::Default
        );
    });
    scroll_into_view(&mut harness, PROXY_DEFAULT_ID);
    assert!(is_laid_out(harness.visual, PROXY_DEFAULT_ID));
    assert!(is_laid_out(harness.visual, PROXY_DIRECT_ID));

    click(harness.visual, PROXY_DIRECT_ID);
    assert_eq!(editor_draft(&harness).proxy, ProxyChoice::Direct);

    let gate = selector(proxy_server_id("gate"));
    scroll_into_view(&mut harness, gate);
    click(harness.visual, gate);
    assert_eq!(
        editor_draft(&harness).proxy,
        ProxyChoice::Server {
            id: "gate".to_string()
        }
    );

    scroll_into_view(&mut harness, PROXY_DEFAULT_ID);
    click(harness.visual, PROXY_DEFAULT_ID);
    assert_eq!(editor_draft(&harness).proxy, ProxyChoice::Default);
}

#[gpui_kit::test]
fn a_deleted_proxy_is_kept_and_flagged_instead_of_replaced(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(vec![summary("saved", "Saved")]), cx);
            picker.set_editor_load_for_test(Ok(ProfileDraft {
                id: Some("saved".to_string()),
                name: "Saved".to_string(),
                host: "host.example".to_string(),
                port: "22".to_string(),
                username: "deploy".to_string(),
                proxy: ProxyChoice::Server {
                    id: "deleted-proxy".to_string(),
                },
                ..ProfileDraft::default()
            }));
        });
    });
    open_edited_row(&mut harness, FIRST_ROW);
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_editor_proxies_for_test("", vec![proxy("office", "Office", "10.0.0.1")], cx);
        });
    });
    scroll_into_view(&mut harness, PROXY_DELETED_HINT_ID);
    assert!(is_laid_out(harness.visual, PROXY_DELETED_HINT_ID));
    assert_eq!(
        editor_draft(&harness).proxy,
        ProxyChoice::Server {
            id: "deleted-proxy".to_string()
        },
        "a deleted proxy must not be silently replaced"
    );
}

#[gpui_kit::test]
fn the_remember_switch_follows_a_manual_password_hop(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    open_blank_editor(&mut harness);

    // A key login alone has no password of its own to keep.
    click(harness.visual, EDITOR_AUTH_KEY_ID);
    assert_eq!(editor_draft(&harness).auth, AuthKind::Key);
    assert!(!is_laid_out(harness.visual, EDITOR_REMEMBER_PASSWORD_ID));

    // Turning the chain on adds a typed-in password hop, whose password can
    // be remembered even though the target signs in with a key.
    scroll_into_view(&mut harness, JUMP_HOSTS_TOGGLE_ID);
    click(harness.visual, JUMP_HOSTS_TOGGLE_ID);
    scroll_into_view(&mut harness, EDITOR_REMEMBER_PASSWORD_ID);
    assert!(is_laid_out(harness.visual, EDITOR_REMEMBER_PASSWORD_ID));
    assert_eq!(jump_host_count(&harness), 1);
    assert_eq!(editor_draft(&harness).auth, AuthKind::Key);
}

#[gpui_kit::test]
fn a_saved_hop_password_shows_a_badge_until_a_new_one_is_typed(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(vec![summary("kept", "Kept")]), cx);
            picker.set_editor_load_for_test(Ok(ProfileDraft {
                id: Some("kept".to_string()),
                name: "Kept".to_string(),
                host: "host.example".to_string(),
                port: "22".to_string(),
                username: "deploy".to_string(),
                auth: AuthKind::Key,
                remember_password: true,
                use_jump_host: true,
                jump_hosts: vec![JumpHostDraft {
                    id: "jump-1".to_string(),
                    host: "bastion.example".to_string(),
                    port: "22".to_string(),
                    username: "jump".to_string(),
                    saved_password_available: true,
                    ..JumpHostDraft::default()
                }],
                ..ProfileDraft::default()
            }));
        });
    });
    open_edited_row(&mut harness, FIRST_ROW);
    let badge = selector(jump_host_field_id(0, "saved-password"));
    let hint = selector(jump_host_field_id(0, "saved-password-hint"));
    scroll_into_view(&mut harness, badge);
    assert!(is_laid_out(harness.visual, badge));
    assert!(
        is_laid_out(harness.visual, hint),
        "the hint explains leaving the field empty"
    );
    assert_eq!(
        hop_password_placeholder(&harness, 0).as_deref(),
        Some("Saved password will be used")
    );

    // Without remembering, the stored hop password is not used, so the form
    // stops claiming it is.
    scroll_into_view(&mut harness, EDITOR_REMEMBER_PASSWORD_ID);
    click(harness.visual, EDITOR_REMEMBER_PASSWORD_ID);
    assert!(!is_laid_out(harness.visual, badge));
    assert!(!is_laid_out(harness.visual, hint));

    click(harness.visual, EDITOR_REMEMBER_PASSWORD_ID);
    scroll_into_view(&mut harness, badge);
    assert!(is_laid_out(harness.visual, badge));

    // A typed password replaces the stored one at once.
    focus_hop_password(&mut harness, 0);
    harness.visual.simulate_input("new-hop");
    assert_eq!(editor_draft(&harness).jump_hosts[0].password, "new-hop");
    assert!(!is_laid_out(harness.visual, badge));
    assert!(!is_laid_out(harness.visual, hint));
}

#[gpui_kit::test]
fn the_chain_previews_its_route_and_clears_after_a_confirmation(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    open_blank_editor(&mut harness);
    let root = harness.root.clone();
    scroll_into_view(&mut harness, JUMP_HOSTS_TOGGLE_ID);
    click(harness.visual, JUMP_HOSTS_TOGGLE_ID);
    type_into(&mut harness, EditorField::Host, "target.example");
    type_into(&mut harness, EditorField::Username, "deploy");
    type_hop(&mut harness, 0, JumpHostErrorField::Host, "hop1.example");
    type_hop(&mut harness, 0, JumpHostErrorField::Username, "jump");
    assert!(
        is_laid_out(harness.visual, JUMP_HOST_ROUTE_ID),
        "the route is shown above the hops"
    );
    harness.visual.update(|_, cx| {
        let route = picker(&root, cx)
            .jump_host_route_for_test(cx)
            .expect("an open chain has a route");
        assert_eq!(route, "jump@hop1.example → deploy@target.example");
    });

    // The add button stops at the eighth hop.
    scroll_into_view(&mut harness, JUMP_HOST_ADD_ID);
    for _ in 0..7 {
        click(harness.visual, JUMP_HOST_ADD_ID);
    }
    assert_eq!(jump_host_count(&harness), 8);
    click(harness.visual, JUMP_HOST_ADD_ID);
    assert_eq!(
        jump_host_count(&harness),
        8,
        "a ninth hop must not be added"
    );

    // Clearing the chain asks first, and cancelling keeps every hop.
    scroll_into_view(&mut harness, JUMP_HOST_CLEAR_ID);
    click(harness.visual, JUMP_HOST_CLEAR_ID);
    assert!(
        is_laid_out(harness.visual, JUMP_HOST_CLEAR_PANEL_ID),
        "clearing asks for a confirmation"
    );
    assert_eq!(jump_host_count(&harness), 8, "asking clears nothing");
    click(harness.visual, JUMP_HOST_CLEAR_CANCEL_ID);
    assert!(!is_laid_out(harness.visual, JUMP_HOST_CLEAR_PANEL_ID));
    assert_eq!(jump_host_count(&harness), 8);

    click(harness.visual, JUMP_HOST_CLEAR_ID);
    click(harness.visual, JUMP_HOST_CLEAR_CONFIRM_ID);
    assert_eq!(jump_host_count(&harness), 0);
    let draft = editor_draft(&harness);
    assert!(!draft.use_jump_host, "clearing also switches the chain off");
    assert!(draft.jump_hosts.is_empty());
    assert!(!is_laid_out(harness.visual, JUMP_HOST_ROUTE_ID));
    assert!(
        !is_laid_out(harness.visual, JUMP_HOST_CLEAR_ID),
        "the clear action goes away with the chain"
    );
}

#[gpui_kit::test]
fn a_saved_hop_flags_its_own_jumps_and_a_deleted_one_shows_its_chip(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    let mut own = summary("own", "Own Jumps");
    own.auth_method = Some("key".to_string());
    own.use_jump_host = Some(true);
    own.jump_hosts = vec!["inner.example".to_string()];
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(vec![summary("kept", "Kept"), own]), cx);
            picker.set_editor_load_for_test(Ok(ProfileDraft {
                id: Some("kept".to_string()),
                name: "Kept".to_string(),
                host: "outer.example".to_string(),
                port: "22".to_string(),
                username: "deploy".to_string(),
                use_jump_host: true,
                jump_hosts: vec![
                    JumpHostDraft {
                        id: "jump-a".to_string(),
                        host: "inner.example".to_string(),
                        username: "jump".to_string(),
                        profile_id: "own".to_string(),
                        ..JumpHostDraft::default()
                    },
                    JumpHostDraft {
                        id: "jump-b".to_string(),
                        host: "gone.example".to_string(),
                        port: "2222".to_string(),
                        username: "jump".to_string(),
                        profile_id: "deleted-hop".to_string(),
                        ..JumpHostDraft::default()
                    },
                ],
                ..ProfileDraft::default()
            }));
        });
    });
    open_edited_row(&mut harness, FIRST_ROW);

    let warning = selector(jump_host_field_id(0, "own-jumps-warning"));
    scroll_into_view(&mut harness, warning);
    assert!(
        is_laid_out(harness.visual, warning),
        "a saved hop with its own jumps explains that they are not used"
    );

    let deleted = selector(jump_host_source_id(1, "deleted-hop"));
    scroll_into_view(&mut harness, deleted);
    assert!(
        is_laid_out(harness.visual, deleted),
        "the deleted saved profile keeps a selected chip"
    );
    let missing = selector(jump_host_field_id(1, "missing"));
    scroll_into_view(&mut harness, missing);
    assert!(is_laid_out(harness.visual, missing));

    // Choosing a saved hop copies its sign-in method, so Manual keeps it.
    let own_chip = selector(jump_host_source_id(0, "own"));
    scroll_into_view(&mut harness, own_chip);
    click(harness.visual, own_chip);
    assert!(matches!(
        editor_draft(&harness).jump_hosts[0].auth,
        AuthKind::Key
    ));
}
