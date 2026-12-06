//! A local launch that cannot start keeps its reason and its saved shell.

use gpui_kit::TestAppContext;
use tterm_core::config::AppConfig;

use super::{binding, broken_shell, local_shell, scoped, screen, with_workspace};

#[gpui_kit::test]
fn a_failed_local_launch_records_its_reason_on_the_binding(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        broken_shell(),
        AppConfig::default(),
        |root, visual, _services| {
            let state = scoped(visual, &root, 1);
            let error = state.start_error().unwrap_or_default().to_string();
            assert!(
                !error.is_empty(),
                "the failed generation kept the reason the shell could not start"
            );
            assert!(
                binding(visual, &root, 1).session().is_none(),
                "no session runs for a shell that never started"
            );
        },
    );
}

#[gpui_kit::test]
fn a_failed_local_tab_keeps_the_shell_it_tried(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        broken_shell(),
        AppConfig::default(),
        |root, visual, _services| {
            let shell = visual.update(|_, cx| {
                root.read(cx)
                    .tabs
                    .get(1)
                    .and_then(|tab| tab.saved.connection.clone())
                    .and_then(|connection| {
                        connection
                            .saved_field("terminalShell")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_string)
                    })
            });
            assert_eq!(
                shell.as_deref(),
                Some("custom"),
                "the tab remembers the shell Retry and the fallback need"
            );
        },
    );
}

#[gpui_kit::test]
fn a_working_local_tab_records_no_start_failure(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        local_shell(),
        AppConfig::default(),
        |root, visual, _services| {
            assert!(scoped(visual, &root, 1).start_error().is_none());
            let model = binding(visual, &root, 1)
                .session()
                .expect("the shell started")
                .model();
            assert!(!screen(&model).contains("no-such-shell"));
        },
    );
}
