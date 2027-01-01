//! The session-customization block and the connection test over a live window.
//!
//! The block sits below the connection options in the scrolling body, so these
//! tests scroll to a chip before clicking it instead of guessing an offset. The
//! connection test never dials a real host here: the picker answers each test
//! with an injected result, the same way the load and save paths do.

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{App, Entity, MouseButton, TestAppContext, VisualTestContext};
use tterm_core::config::AppConfig;
use tterm_core::config::keyword_highlight::HighlightSet;
use tterm_core::config::tab_icons::TabIconStyle;
use tterm_core::profiles::types::TestConnectionResult;

use super::super::profile::{AuthKind, JumpHostDraft, JumpHostErrorField, ProfileDraft};
use super::super::{
    EDIT_BUTTON_ID, EDITOR_CANCEL_ID, EMPTY_NEW_BUTTON_ID, NEW_BUTTON_ID, OPEN_BUTTON_ID,
};
use super::SavedConnectionsUi;
use super::draft::{EditorValues, build_draft};
use super::session_view::{
    EDITOR_HIGHLIGHT_SET_ID, EDITOR_LOGIN_SCRIPT_ID, EDITOR_SESSION_ID, EDITOR_SESSION_LOG_ID,
    EDITOR_SFTP_START_DIRECTORY_ID, EDITOR_SHELL_INTEGRATION_ID, EDITOR_TAB_ICON_ID,
    EDITOR_TAB_ICON_PICKER_ID, EDITOR_TAB_ICON_TOGGLE_ID, EDITOR_TERMINAL_THEME_ID, SessionOption,
};
use super::state::EditorField;
use super::test_connection::{
    ConnectionTestOutcome, EDITOR_TEST_FAILURE_ID, EDITOR_TEST_ID, EDITOR_TEST_SUCCESS_ID,
};
use super::view::EDITOR_BODY_ID;
use crate::app::command::CommandSpec;
use crate::app::runtime::{GpuiRuntime, test_runtime};
use crate::app::window::Prototype;
use crate::app::window::session::split_session_tests::make_workspace_with;

struct Harness<'a> {
    _runtime: GpuiRuntime,
    root: Entity<Prototype>,
    visual: &'a mut VisualTestContext,
}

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
    harness_with_config(cx, AppConfig::default())
}

fn harness_with_config<'a>(cx: &'a mut TestAppContext, config: AppConfig) -> Harness<'a> {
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
    let (root, visual) =
        cx.add_window_view(|_, cx| make_workspace_with(&runtime, events, shell(), config, cx));
    Harness {
        _runtime: runtime,
        root,
        visual,
    }
}

/// A workspace whose configuration holds one saved highlight set.
fn session_harness<'a>(cx: &'a mut TestAppContext) -> Harness<'a> {
    let mut config = AppConfig::default();
    config.keyword_highlight.sets = Some(vec![HighlightSet {
        id: "ops".to_string(),
        name: "Ops".to_string(),
        rules: Vec::new(),
    }]);
    harness_with_config(cx, config)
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

fn open_picker(harness: &mut Harness<'_>) {
    click(harness.visual, OPEN_BUTTON_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
}

/// Scrolls the editor body down by `offset` logical pixels.
fn scroll_body(harness: &mut Harness<'_>, offset: f32) {
    let root = harness.root.clone();
    harness.visual.update(|window, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.scroll_editor_body_for_test(-offset, cx);
        });
        window.render_frame(cx);
    });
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

/// Scrolls until the chip is inside the body, then clicks it.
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

/// Presses a swatch of the picker's color row.
///
/// The row is a child entity of the picker, so its swatches carry no debug
/// selector: the test scrolls the row into the body and presses the swatch by
/// the id it draws with.
fn click_swatch(harness: &mut Harness<'_>, color: &str) {
    let mut offset = 0.0;
    while offset <= 6000.0 {
        scroll_body(harness, offset);
        if is_body_visible(
            harness,
            selector(SavedConnectionsUi::tab_icon_color_section_id()),
        ) {
            break;
        }
        offset += 40.0;
    }
    assert!(
        is_body_visible(
            harness,
            selector(SavedConnectionsUi::tab_icon_color_section_id())
        ),
        "the color row never scrolled into the editor body"
    );
    let id = gpui_kit::ElementId::Name(SavedConnectionsUi::tab_icon_color_id(color).into());
    harness.visual.update(|window, cx| window.click(id, cx));
    harness.visual.update(|window, cx| window.render_frame(cx));
}

fn focus_field(harness: &mut Harness<'_>, field: EditorField) {
    let root = harness.root.clone();
    harness.visual.update(|window, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.focus_editor_field_for_test(field, window, cx);
        });
    });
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

fn test_message(harness: &Harness<'_>) -> Option<String> {
    harness
        .visual
        .read(|cx| picker(&harness.root, cx).editor_test_message_for_test(cx))
}

/// A saved connection that already carries every session choice.
fn loaded_session_draft() -> ProfileDraft {
    ProfileDraft {
        id: Some("session".to_string()),
        name: "Session".to_string(),
        host: "prod.example.com".to_string(),
        port: "22".to_string(),
        username: "deploy".to_string(),
        auth: AuthKind::Agent,
        terminal_theme: "midnight".to_string(),
        highlight_set: "ops".to_string(),
        login_script: "cd /srv/app\nsudo -i".to_string(),
        ssh_shell_integration: Some(true),
        session_log: Some("never".to_string()),
        sftp_start_directory: Some("home".to_string()),
        tab_icon: Some(TabIconStyle {
            icon: Some("server".to_string()),
            color: Some("#ff0000".to_string()),
        }),
        group_path: "Prod / Web".to_string(),
        group_changed: false,
        ..ProfileDraft::default()
    }
}

#[gpui_kit::test]
fn editing_all_seven_session_fields_saves_them_exactly(cx: &mut TestAppContext) {
    let mut harness = session_harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(Vec::new()), cx);
            picker.set_editor_save_for_test(Ok("session-saved".to_string()));
        });
    });
    open_picker(&mut harness);
    click(harness.visual, EMPTY_NEW_BUTTON_ID);
    focus_field(&mut harness, EditorField::Host);
    harness.visual.simulate_input("prod.example.com");
    focus_field(&mut harness, EditorField::Username);
    harness.visual.simulate_input("deploy");

    assert!(is_laid_out(harness.visual, EDITOR_SESSION_ID));
    assert!(is_laid_out(harness.visual, EDITOR_TERMINAL_THEME_ID));
    assert!(is_laid_out(harness.visual, EDITOR_HIGHLIGHT_SET_ID));
    assert!(is_laid_out(harness.visual, EDITOR_LOGIN_SCRIPT_ID));
    assert!(is_laid_out(harness.visual, EDITOR_SHELL_INTEGRATION_ID));
    assert!(is_laid_out(harness.visual, EDITOR_SESSION_LOG_ID));
    assert!(is_laid_out(harness.visual, EDITOR_SFTP_START_DIRECTORY_ID));
    assert!(is_laid_out(harness.visual, EDITOR_TAB_ICON_ID));

    // A new connection follows the app for every one of the seven choices.
    let before = editor_values(&harness);
    assert_eq!(before.terminal_theme, "");
    assert_eq!(before.highlight_set, "default");
    assert_eq!(before.login_script, "");
    assert_eq!(before.ssh_shell_integration, None);
    assert_eq!(before.session_log, None);
    assert_eq!(before.sftp_start_directory, None);
    assert_eq!(before.tab_icon, None);

    click_scrolled(
        &mut harness,
        selector(SavedConnectionsUi::theme_choice_id("ocean")),
    );
    assert_eq!(editor_values(&harness).terminal_theme, "ocean");
    click_scrolled(
        &mut harness,
        selector(SavedConnectionsUi::highlight_choice_id("ops")),
    );
    assert_eq!(editor_values(&harness).highlight_set, "ops");
    click_scrolled(
        &mut harness,
        selector(SavedConnectionsUi::session_option_choice_id(
            SessionOption::ShellIntegration,
            "on",
        )),
    );
    assert_eq!(editor_values(&harness).ssh_shell_integration, Some(true));
    click_scrolled(
        &mut harness,
        selector(SavedConnectionsUi::session_option_choice_id(
            SessionOption::SessionLog,
            "always",
        )),
    );
    assert_eq!(
        editor_values(&harness).session_log.as_deref(),
        Some("always")
    );
    click_scrolled(
        &mut harness,
        selector(SavedConnectionsUi::session_option_choice_id(
            SessionOption::SftpStartDirectory,
            "terminal",
        )),
    );
    assert_eq!(
        editor_values(&harness).sftp_start_directory.as_deref(),
        Some("terminal")
    );
    click_scrolled(&mut harness, EDITOR_TAB_ICON_TOGGLE_ID);
    assert!(is_laid_out(harness.visual, EDITOR_TAB_ICON_PICKER_ID));
    click_scrolled(
        &mut harness,
        selector(SavedConnectionsUi::tab_icon_choice_id("database")),
    );
    assert_eq!(
        editor_values(&harness).tab_icon,
        Some(TabIconStyle {
            icon: Some("database".to_string()),
            color: None,
        })
    );
    let root = harness.root.clone();
    harness.visual.update(|window, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker
                .editor
                .as_ref()
                .expect("editor")
                .session
                .login_script
                .update(cx, |state, cx| state.focus(window, cx));
        });
    });
    harness.visual.simulate_input("cd /srv/app");
    assert_eq!(editor_values(&harness).login_script, "cd /srv/app");
    let draft = editor_draft(&harness);
    assert_eq!(draft.login_script, "cd /srv/app");
    assert_eq!(draft.highlight_set, "ops");

    click(harness.visual, super::super::EDITOR_SAVE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(!picker.editor_is_open(), "the valid form saves");
        let submitted = picker.submitted_editor_draft_for_test().expect("draft");
        assert_eq!(submitted.host, "prod.example.com");
        assert_eq!(submitted.username, "deploy");
        assert_eq!(submitted.terminal_theme, "ocean");
        assert_eq!(submitted.highlight_set, "ops");
        assert_eq!(submitted.login_script, "cd /srv/app");
        assert_eq!(submitted.ssh_shell_integration, Some(true));
        assert_eq!(submitted.session_log.as_deref(), Some("always"));
        assert_eq!(submitted.sftp_start_directory.as_deref(), Some("terminal"));
        assert_eq!(
            submitted.tab_icon,
            Some(TabIconStyle {
                icon: Some("database".to_string()),
                color: None,
            })
        );
    });
}

#[gpui_kit::test]
fn loading_a_profile_shows_its_session_customization(cx: &mut TestAppContext) {
    let loaded = loaded_session_draft();
    let mut harness = session_harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(
                Ok(vec![tterm_core::profiles::launch::SavedSshProfileSummary {
                    id: "session".to_string(),
                    name: "Session".to_string(),
                    username: Some("deploy".to_string()),
                    host: Some("prod.example.com".to_string()),
                    port: Some(22),
                    group_path: Some("Prod / Web".to_string()),
                    auth_method: None,
                    use_jump_host: None,
                    jump_hosts: Vec::new(),
                }]),
                cx,
            );
            picker.set_editor_load_for_test(Ok(loaded.clone()));
            picker.set_editor_save_for_test(Ok("session".to_string()));
        });
    });
    open_picker(&mut harness);
    click(harness.visual, "saved-connections-row-0");
    click(harness.visual, super::super::EDIT_BUTTON_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(picker(&root, cx).editor_is_open());
    });

    let values = editor_values(&harness);
    assert_eq!(values.terminal_theme, "midnight");
    assert_eq!(values.highlight_set, "ops");
    assert_eq!(
        harness
            .visual
            .read(|cx| picker(&harness.root, cx).editor_login_script_for_test(cx)),
        Some("cd /srv/app\nsudo -i".to_string())
    );
    assert_eq!(
        values.login_script, "cd /srv/app\nsudo -i",
        "an untouched field keeps the script's line breaks"
    );
    assert_eq!(values.ssh_shell_integration, Some(true));
    assert_eq!(values.session_log.as_deref(), Some("never"));
    assert_eq!(values.sftp_start_directory.as_deref(), Some("home"));
    assert_eq!(values.tab_icon, loaded.tab_icon);
    // The picker the row builds carries the icon the profile loaded, which
    // its reset button only shows while a choice is made.
    click_scrolled(&mut harness, EDITOR_TAB_ICON_TOGGLE_ID);
    assert!(
        is_laid_out(
            harness.visual,
            selector(SavedConnectionsUi::tab_icon_reset_id())
        ),
        "the loaded icon reaches the picker"
    );
    // The saved theme is not a preset, so its own chip stays selected.
    assert!(is_laid_out(
        harness.visual,
        selector(SavedConnectionsUi::theme_choice_id("midnight"))
    ));

    // Saving an untouched form writes every loaded choice back verbatim.
    click(harness.visual, super::super::EDITOR_SAVE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(!picker.editor_is_open());
        let submitted = picker.submitted_editor_draft_for_test().expect("draft");
        assert_eq!(submitted.terminal_theme, "midnight");
        assert_eq!(submitted.highlight_set, "ops");
        assert_eq!(submitted.login_script, "cd /srv/app\nsudo -i");
        assert_eq!(submitted.ssh_shell_integration, Some(true));
        assert_eq!(submitted.session_log.as_deref(), Some("never"));
        assert_eq!(submitted.sftp_start_directory.as_deref(), Some("home"));
        assert_eq!(
            submitted.tab_icon,
            Some(TabIconStyle {
                icon: Some("server".to_string()),
                color: Some("#ff0000".to_string()),
            })
        );
    });
}

#[gpui_kit::test]
fn the_connection_editor_edits_the_icon_and_its_color(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    open_blank_editor(&mut harness);

    // The picker stays folded until the user asks for it, so the form keeps
    // its height, as `ConnectionIconField.tsx` does.
    assert!(is_laid_out(harness.visual, EDITOR_TAB_ICON_ID));
    assert!(!is_laid_out(harness.visual, EDITOR_TAB_ICON_PICKER_ID));
    click_scrolled(&mut harness, EDITOR_TAB_ICON_TOGGLE_ID);
    assert!(is_laid_out(harness.visual, EDITOR_TAB_ICON_PICKER_ID));

    click_scrolled(
        &mut harness,
        selector(SavedConnectionsUi::tab_icon_choice_id("database")),
    );
    assert_eq!(
        editor_values(&harness).tab_icon,
        Some(TabIconStyle {
            icon: Some("database".to_string()),
            color: None,
        })
    );

    click_swatch(&mut harness, "#4caf7a");
    assert_eq!(
        editor_values(&harness).tab_icon,
        Some(TabIconStyle {
            icon: Some("database".to_string()),
            color: Some("#4caf7a".to_string()),
        }),
        "the color the user picked reaches the draft beside the icon"
    );
    assert_eq!(
        editor_draft(&harness).tab_icon,
        editor_values(&harness).tab_icon
    );

    // A logo carries the color it is drawn in, and the draft keeps it.
    click_scrolled(
        &mut harness,
        selector(SavedConnectionsUi::tab_icon_choice_id("logo:bash")),
    );
    assert_eq!(
        editor_values(&harness).tab_icon,
        Some(TabIconStyle {
            icon: Some("logo:bash".to_string()),
            color: Some("#4eaa25".to_string()),
        })
    );

    // Dropping the choice shows the host's own icon again.
    click_scrolled(
        &mut harness,
        selector(SavedConnectionsUi::tab_icon_reset_id()),
    );
    assert_eq!(editor_values(&harness).tab_icon, None);
}

#[gpui_kit::test]
fn the_connection_editor_hides_the_icon_row_while_icons_are_off(cx: &mut TestAppContext) {
    let mut config = AppConfig::default();
    config.tab_icons.enabled = false;
    let mut harness = harness_with_config(cx, config);
    open_blank_editor(&mut harness);
    assert!(is_laid_out(harness.visual, EDITOR_SESSION_ID));
    assert!(
        !is_laid_out(harness.visual, EDITOR_TAB_ICON_ID),
        "a connection shows no icon row while the app shows no icons"
    );
}

/// Opens the blank new-connection form over an empty saved list.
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

#[gpui_kit::test]
fn a_test_connection_needs_a_valid_form(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(Vec::new()), cx);
        });
    });
    open_picker(&mut harness);
    click(harness.visual, EMPTY_NEW_BUTTON_ID);
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, _| {
            picker.set_editor_test_for_test(Ok(TestConnectionResult {
                message: "unused".to_string(),
                network_latency_ms: Some(1),
            }));
        });
    });
    assert!(is_laid_out(harness.visual, EDITOR_TEST_ID));
    click(harness.visual, EDITOR_TEST_ID);
    harness.visual.update(|window, cx| {
        let picker = picker(&root, cx);
        assert!(
            picker.editor_test_outcome_for_test().is_none(),
            "an invalid form must not test"
        );
        assert!(picker.editor_error_for_test().is_some());
        assert!(
            picker.editor_field_focused_for_test(EditorField::Host, window, cx),
            "the failing field takes the keyboard"
        );
        assert!(picker.editor_is_open());
    });
    assert!(
        !is_laid_out(harness.visual, EDITOR_TEST_SUCCESS_ID),
        "no banner appears for a form that was never dialled"
    );
}

#[gpui_kit::test]
fn a_successful_test_shows_the_latency_and_saves_nothing(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(Vec::new()), cx);
        });
    });
    open_picker(&mut harness);
    click(harness.visual, EMPTY_NEW_BUTTON_ID);
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, _| {
            picker.set_editor_test_for_test(Ok(TestConnectionResult {
                message: "connected".to_string(),
                network_latency_ms: Some(42),
            }));
        });
    });
    focus_field(&mut harness, EditorField::Host);
    harness.visual.simulate_input("prod.example.com");
    focus_field(&mut harness, EditorField::Username);
    harness.visual.simulate_input("deploy");
    click(harness.visual, EDITOR_TEST_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(!picker.editor_testing_for_test());
        assert_eq!(
            picker.editor_test_outcome_for_test(),
            Some(&ConnectionTestOutcome::Connected {
                target: "deploy@prod.example.com:22".to_string(),
                latency_ms: Some(42),
            })
        );
        assert!(picker.editor_is_open(), "a test leaves the form open");
        assert!(picker.is_open());
        assert!(
            picker.submitted_editor_draft_for_test().is_none(),
            "a test never saves"
        );
        assert!(picker.profiles().is_empty());
    });
    let message = test_message(&harness).expect("the banner has text");
    assert!(message.contains("deploy@prod.example.com:22"), "{message}");
    assert!(message.contains("42"), "{message}");
    assert!(is_laid_out(harness.visual, EDITOR_TEST_SUCCESS_ID));

    // A service that cannot measure latency says so instead.
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, _| {
            picker.set_editor_test_for_test(Ok(TestConnectionResult {
                message: "connected".to_string(),
                network_latency_ms: None,
            }));
        });
    });
    click(harness.visual, EDITOR_TEST_ID);
    assert!(is_laid_out(harness.visual, EDITOR_TEST_SUCCESS_ID));
    let message = test_message(&harness).expect("the banner has text");
    assert!(message.contains("deploy@prod.example.com:22"), "{message}");
    assert!(!message.contains("42"), "{message}");
    harness.visual.update(|_, cx| {
        assert_eq!(
            picker(&root, cx).editor_test_outcome_for_test(),
            Some(&ConnectionTestOutcome::Connected {
                target: "deploy@prod.example.com:22".to_string(),
                latency_ms: None,
            })
        );
    });
}

#[gpui_kit::test]
fn a_failed_test_shows_the_service_message(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(Vec::new()), cx);
        });
    });
    open_picker(&mut harness);
    click(harness.visual, EMPTY_NEW_BUTTON_ID);
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, _| {
            picker.set_editor_test_for_test(Err("Permission denied (publickey)".to_string()));
        });
    });
    focus_field(&mut harness, EditorField::Host);
    harness.visual.simulate_input("prod.example.com");
    focus_field(&mut harness, EditorField::Username);
    harness.visual.simulate_input("deploy");
    click(harness.visual, EDITOR_TEST_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(
            picker.editor_test_outcome_for_test(),
            Some(&ConnectionTestOutcome::Failed(
                "Permission denied (publickey)".to_string()
            ))
        );
        assert!(picker.editor_is_open());
        assert!(picker.is_open());
    });
    let message = test_message(&harness).expect("the banner has text");
    assert!(
        message.contains("Permission denied (publickey)"),
        "{message}"
    );
    assert!(is_laid_out(harness.visual, EDITOR_TEST_FAILURE_ID));
    assert!(!is_laid_out(harness.visual, EDITOR_TEST_SUCCESS_ID));
}

#[gpui_kit::test]
fn a_late_test_result_is_dropped_after_the_editor_closes(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(Vec::new()), cx);
        });
    });
    open_picker(&mut harness);
    click(harness.visual, EMPTY_NEW_BUTTON_ID);
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, _| {
            picker.set_editor_test_for_test(Ok(TestConnectionResult {
                message: "connected".to_string(),
                network_latency_ms: Some(7),
            }));
        });
    });
    focus_field(&mut harness, EditorField::Host);
    harness.visual.simulate_input("prod.example.com");
    focus_field(&mut harness, EditorField::Username);
    harness.visual.simulate_input("deploy");
    click(harness.visual, EDITOR_TEST_ID);
    let (generation, test_generation) = harness.visual.update(|_, cx| {
        let picker = picker(&root, cx);
        assert!(picker.editor_test_outcome_for_test().is_some());
        (
            picker.editor_generation_for_test(),
            picker
                .editor_test_generation_for_test()
                .expect("a test ran"),
        )
    });

    click(harness.visual, EDITOR_CANCEL_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(!picker(&root, cx).editor_is_open());
    });
    // The answer of the cancelled test arrives after the form is gone.
    let late = || {
        Ok(TestConnectionResult {
            message: "connected".to_string(),
            network_latency_ms: Some(7),
        })
    };
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.finish_editor_test_for_test(
                generation,
                test_generation,
                "deploy@prod.example.com:22".to_string(),
                late(),
                cx,
            );
        });
    });
    click(harness.visual, NEW_BUTTON_ID);
    // A reopened form has its own generations, so the old answer is dropped.
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.finish_editor_test_for_test(
                generation,
                test_generation,
                "deploy@prod.example.com:22".to_string(),
                late(),
                cx,
            );
        });
    });
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(picker.editor_is_open());
        assert!(
            picker.editor_test_outcome_for_test().is_none(),
            "the previous form's answer must not paint here"
        );
        assert!(!picker.editor_testing_for_test());
    });
    assert!(!is_laid_out(harness.visual, EDITOR_TEST_SUCCESS_ID));
}

#[test]
fn a_saved_icon_and_the_picker_icon_describe_the_same_choice() {
    // A distribution logo with a custom tint keeps both parts through the
    // conversion the editor and the draft use.
    let saved = TabIconStyle {
        icon: Some("distro:arch".to_string()),
        color: Some("#aabbcc".to_string()),
    };
    let picker = super::state::picker_style(&saved);
    assert_eq!(picker.icon.as_deref(), Some("distro:arch"));
    assert_eq!(picker.color.as_deref(), Some("#aabbcc"));
    assert_eq!(super::state::saved_icon_style(&picker), saved);

    let logo = TabIconStyle {
        icon: Some("logo:bash".to_string()),
        color: None,
    };
    assert_eq!(
        super::state::saved_icon_style(&super::state::picker_style(&logo)),
        logo
    );
}

#[test]
fn a_draft_writes_the_session_choices_the_form_reads() {
    let values = EditorValues {
        terminal_theme: "ocean".to_string(),
        highlight_set: "off".to_string(),
        login_script: "cd /srv\nsudo -i".to_string(),
        ssh_shell_integration: Some(false),
        session_log: Some("always".to_string()),
        sftp_start_directory: Some("last".to_string()),
        tab_icon: Some(TabIconStyle {
            icon: Some("cloud".to_string()),
            color: None,
        }),
        ..blank_values()
    };
    let draft = build_draft(None, values);
    assert_eq!(draft.terminal_theme, "ocean");
    assert_eq!(draft.highlight_set, "off");
    assert_eq!(draft.login_script, "cd /srv\nsudo -i");
    assert_eq!(draft.ssh_shell_integration, Some(false));
    assert_eq!(draft.session_log.as_deref(), Some("always"));
    assert_eq!(draft.sftp_start_directory.as_deref(), Some("last"));
    assert_eq!(
        draft.tab_icon,
        Some(TabIconStyle {
            icon: Some("cloud".to_string()),
            color: None,
        })
    );
}

#[test]
fn a_test_target_names_the_port_the_form_holds() {
    let draft = ProfileDraft {
        host: "prod.example.com".to_string(),
        username: "deploy".to_string(),
        port: "2222".to_string(),
        ..ProfileDraft::default()
    };
    assert_eq!(
        super::test_connection::test_target(&draft),
        "deploy@prod.example.com:2222"
    );
    let blank_port = ProfileDraft {
        port: String::new(),
        ..draft
    };
    assert_eq!(
        super::test_connection::test_target(&blank_port),
        "deploy@prod.example.com:22"
    );
}

/// The minimum values Save accepts, so a unit test can change one field.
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
        keepalive_interval_secs: "15".to_string(),
        keepalive_count_max: "3".to_string(),
        encoding: "utf-8".to_string(),
        use_jump_host: false,
        jump_hosts: Vec::new(),
        proxy: tterm_core::proxy::ProxyChoice::Default,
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
fn a_test_connection_focuses_an_invalid_jump_host_field(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(
                Ok(vec![tterm_core::profiles::launch::SavedSshProfileSummary {
                    id: "bad-hop".to_string(),
                    name: "Bad Hop".to_string(),
                    username: Some("deploy".to_string()),
                    host: Some("prod.example.com".to_string()),
                    port: Some(22),
                    group_path: None,
                    auth_method: None,
                    use_jump_host: None,
                    jump_hosts: Vec::new(),
                }]),
                cx,
            );
            picker.set_editor_load_for_test(Ok(ProfileDraft {
                id: Some("bad-hop".to_string()),
                name: "Bad Hop".to_string(),
                host: "prod.example.com".to_string(),
                port: "22".to_string(),
                username: "deploy".to_string(),
                use_jump_host: true,
                jump_hosts: vec![JumpHostDraft {
                    id: "jump-1".to_string(),
                    port: "22".to_string(),
                    ..JumpHostDraft::default()
                }],
                ..ProfileDraft::default()
            }));
            picker.set_editor_test_for_test(Ok(TestConnectionResult {
                message: "unused".to_string(),
                network_latency_ms: Some(1),
            }));
        });
    });
    open_picker(&mut harness);
    click(harness.visual, "saved-connections-row-0");
    click(harness.visual, EDIT_BUTTON_ID);
    assert!(is_laid_out(harness.visual, EDITOR_TEST_ID));
    click(harness.visual, EDITOR_TEST_ID);
    harness.visual.update(|window, cx| {
        let picker = picker(&root, cx);
        assert!(
            picker.editor_test_outcome_for_test().is_none(),
            "an invalid hop must not be dialled"
        );
        assert!(picker.editor_error_for_test().is_some());
        assert!(
            picker.jump_host_field_focused_for_test(0, JumpHostErrorField::Host, window, cx),
            "a failed hop takes the keyboard, not the dialog"
        );
    });
}
