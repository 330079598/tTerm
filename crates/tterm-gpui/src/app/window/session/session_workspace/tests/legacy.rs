use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use tterm_core::session_restore::scrollback::{
    ScrollbackSnapshot, read_legacy_snapshot, write_snapshots,
};
use tterm_core::session_restore::workspace::{WorkspaceSnapshot, encode_session};
use tterm_core::session_restore::write_session;
use tterm_terminal::color::{Color, NamedColor};
use tterm_terminal::terminal::{Scroll, Terminal};

use crate::app::runtime::{GpuiRuntime, test_runtime};
use crate::app::session::Session;

use super::restart::TestDatabase;
use super::{
    CommandSpec, Prototype, SaveQueue, StartupWorkspace, local_tab, make_startup_window_with_config,
};

/// The snapshot the Tauri version's own serializer wrote; see
/// `src/components/TerminalTab/legacySnapshotFixture.test.ts` for the generation
/// command and pinned package versions.
const FIXTURE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/fixtures/tauri/scrollback.json"
));

/// Set in the child process, which then uses the root the parent created.
const ROOT: &str = "TTERM_TEST_LEGACY_SNAPSHOT_TEMP_ROOT";

/// The saved tabs the seeded workspace opens, in order. Three have a usable
/// snapshot; the rest are damaged, truncated, oversized or absent.
const TABS: [&str; 7] = [
    "legacy-one",
    "legacy-two",
    "legacy-three",
    "legacy-broken",
    "legacy-truncated",
    "legacy-huge",
    "legacy-missing",
];

/// The tabs whose snapshots the reader must keep, sorted by id.
const RESTORED: [&str; 3] = ["legacy-one", "legacy-three", "legacy-two"];

/// A snapshot that would change the title, write the clipboard, notify, report
/// shell integration and answer queries if it went through the live parser.
/// The import must draw `SNAPSHOT-LINK` and `hostile-visible` and drop the rest.
const HOSTILE: &str = concat!(
    "\x1b]0;SNAPSHOT-TITLE\x07",
    "\x1b]52;c;SNAPCLIP\x07",
    "\x1b]52;c;?\x07",
    "\x1b]9;SNAPSHOT-NOTIFY\x07",
    "\x1b]133;A;SNAPSHOT-COMMAND\x07",
    "\x1b[c\x1b[6n\x1b[14t",
    "\x1b[?1049h\x1b[?1000h\x1b[?2004h\x1b[?25l\x1b[4h",
    "\x1b]8;;https://example.com\x07SNAPSHOT-LINK\x1b]8;;\x07\r\n",
    "hostile-visible\r\n",
);

fn fixture_content() -> String {
    let fixture: serde_json::Value = serde_json::from_str(FIXTURE).unwrap();
    fixture["serialized"].as_str().unwrap().to_owned()
}

/// Writes the Tauri-format snapshots and the saved workspace beside them.
fn seed(config: &Path) -> PathBuf {
    let dir = config.join("scrollback");
    fs::create_dir_all(&dir).unwrap();
    let fixture = fixture_content();
    write_snapshots(
        &dir,
        &[
            ScrollbackSnapshot {
                tab_id: "legacy-one".into(),
                content: fixture.clone(),
            },
            // A different line at the top proves the map is keyed by tab id
            // rather than by the order the tabs were opened.
            ScrollbackSnapshot {
                tab_id: "legacy-two".into(),
                content: format!("second-tab-only\r\n{fixture}"),
            },
            ScrollbackSnapshot {
                tab_id: "legacy-three".into(),
                content: HOSTILE.into(),
            },
            // A tab that is no longer in the workspace must survive untouched.
            ScrollbackSnapshot {
                tab_id: "not-open".into(),
                content: "unowned Tauri history\n".into(),
            },
        ],
    )
    .unwrap();
    fs::write(dir.join("legacy-broken.gz"), b"incomplete").unwrap();
    // The last gzip byte holds the trailer, so this snapshot cannot be read.
    let mut truncated = fs::read(dir.join("legacy-two.gz")).unwrap();
    truncated.truncate(truncated.len() - 1);
    fs::write(dir.join("legacy-truncated.gz"), truncated).unwrap();
    // The reader refuses a file this large before it reads it.
    let huge = fs::File::create(dir.join("legacy-huge.gz")).unwrap();
    huge.set_len(32 * 1024 * 1024 + 1).unwrap();
    drop(huge);
    let shell = if cfg!(windows) { "cmd" } else { "auto" };
    let snapshot = WorkspaceSnapshot {
        tabs: TABS
            .map(|id| {
                let mut tab = local_tab(serde_json::json!({
                    "type": "terminal",
                    "terminalShell": shell,
                }));
                tab.set_id(id.to_owned());
                tab
            })
            .into(),
        active_tab_id: Some("legacy-one".into()),
        groups: vec![],
    };
    tterm_core::db::write(|conn| write_session(conn, encode_session(snapshot, 1))).unwrap();
    dir
}

fn contents(dir: &Path) -> BTreeMap<OsString, Vec<u8>> {
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            (entry.file_name(), fs::read(entry.path()).unwrap())
        })
        .collect()
}

/// The frozen Tauri snapshot with the two indent levels the replay test
/// needs. The fixture's own bytes are appended to, not edited.
fn indented_fixture_content() -> String {
    format!(
        "{}\r\n  indented-two\r\n\r\n      indented-six\r\n",
        fixture_content()
    )
}

/// A one-tab workspace whose saved scrollback is the indented fixture.
fn seed_indented(config: &Path) -> PathBuf {
    let dir = config.join("scrollback");
    fs::create_dir_all(&dir).unwrap();
    write_snapshots(
        &dir,
        &[ScrollbackSnapshot {
            tab_id: "indented-one".into(),
            content: indented_fixture_content(),
        }],
    )
    .unwrap();
    let shell = if cfg!(windows) { "cmd" } else { "auto" };
    let mut tab = local_tab(serde_json::json!({
        "type": "terminal",
        "terminalShell": shell,
    }));
    tab.set_id("indented-one".into());
    let snapshot = WorkspaceSnapshot {
        tabs: vec![tab],
        active_tab_id: Some("indented-one".into()),
        groups: vec![],
    };
    tterm_core::db::write(|conn| write_session(conn, encode_session(snapshot, 1))).unwrap();
    dir
}

/// True when `content` has a logical newline that is not part of CRLF.
fn has_bare_linefeed(content: &str) -> bool {
    let bytes = content.as_bytes();
    bytes
        .iter()
        .enumerate()
        .any(|(index, byte)| *byte == b'\n' && (index == 0 || bytes[index - 1] != b'\r'))
}

/// The two differently indented lines and the blank line between them must
/// keep their exact columns; a down-only LF replay shifts each line right.
fn assert_indented_layout(text: &str) {
    let lines: Vec<&str> = text.lines().collect();
    let two = lines
        .iter()
        .position(|line| line.trim_end() == "  indented-two")
        .unwrap_or_else(|| panic!("missing the two-space line: {text:?}"));
    assert_eq!(
        lines[two], "  indented-two",
        "the two-space line moved: {text:?}"
    );
    assert_eq!(lines[two + 1], "", "the blank line was lost: {text:?}");
    assert_eq!(
        lines[two + 2],
        "      indented-six",
        "the six-space line moved: {text:?}"
    );
}

/// The frozen fixture's `red 中文` row must keep the palette color it was
/// saved with, and the reset after it must leave the rest of the row at the
/// default color. Only scrolling and a read-only snapshot are involved, so the
/// live parser is not fed anything.
fn assert_fixture_red_row_keeps_its_color(model: &Terminal, retained: &str) {
    let red_line = retained
        .lines()
        .position(|line| line.contains("red 中文"))
        .unwrap_or_else(|| panic!("the fixture's red row is missing: {retained:?}"));
    model.scroll_to_retained_line(red_line as i64);
    let snapshot = model.snapshot();
    model.scroll(Scroll::Bottom);
    let (row, column) = snapshot
        .rows()
        .iter()
        .find_map(|row| {
            row.cells()
                .windows(3)
                .position(|cells| cells.iter().map(|cell| cell.ch).eq("red".chars()))
                .map(|column| (row, column))
        })
        .unwrap_or_else(|| panic!("the red cells are not on screen: {retained:?}"));
    assert!(
        row.cells()[column..column + 3]
            .iter()
            .all(|cell| cell.foreground == Color::Named(NamedColor::Red)),
        "the fixture's red lost its palette color"
    );
    // Three red cells, then the space after the reset and 中 itself.
    for later in [column + 3, column + 4] {
        assert_eq!(
            row.cells().get(later).map(|cell| cell.foreground),
            Some(Color::Named(NamedColor::Foreground)),
            "the reset after the red run did not restore the default color"
        );
    }
}

/// The live session of the restored tab `id`.
fn restored_session(view: &Entity<Prototype>, id: &str, cx: &mut gpui_kit::App) -> Arc<Session> {
    view.read(cx)
        .tabs
        .ordered()
        .find(|(_, tab)| tab.saved_id() == id)
        .and_then(|(_, tab)| tab.binding.as_ref().and_then(|binding| binding.session()))
        .unwrap_or_else(|| panic!("{id} has no live session"))
}

fn retained(model: &Terminal) -> String {
    model
        .retained_rows(0, 128)
        .rows()
        .iter()
        .map(|row| String::from_utf16_lossy(row.units()))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Core storage is process-global. Each scenario runs in a child process with
/// its own data root, so it neither races other tests for the singleton nor
/// opens a user's database. The parent returns `None` once the child passed.
fn isolated_root(test: &str) -> Option<PathBuf> {
    let Some(root) = std::env::var_os(ROOT) else {
        let temp = TestDatabase::new();
        let result = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test, "--nocapture"])
            .env(ROOT, &temp.directory)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&result.stdout);
        assert!(
            result.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&result.stderr)
        );
        return None;
    };
    let root = PathBuf::from(root).canonicalize().unwrap();
    assert_eq!(
        root.parent(),
        Some(std::env::temp_dir().canonicalize().unwrap().as_path())
    );
    assert!(
        root.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("tterm-gpui-restart-")
    );
    Some(root)
}

/// Points the process-global config and database at `root` and returns the
/// config directory the Tauri client would have written its snapshots to.
fn init_root(runtime: &GpuiRuntime, root: &Path) -> PathBuf {
    let mut paths = runtime.services.shared.paths.as_ref().clone();
    paths.config_dir = root.join("config");
    fs::create_dir(&paths.config_dir).unwrap();
    tterm_core::config::paths::init_config_dir(&paths).unwrap();
    tterm_core::db::init().unwrap();
    paths.config_dir
}

fn sorted_ids(workspace: &StartupWorkspace) -> Vec<String> {
    let mut ids: Vec<_> = workspace.legacy.keys().cloned().collect();
    ids.sort();
    ids
}

fn open_startup<'a>(
    cx: &'a mut TestAppContext,
    runtime: &mut GpuiRuntime,
    workspace: StartupWorkspace,
    command: CommandSpec,
) -> (Entity<Prototype>, &'a mut VisualTestContext) {
    let events = std::mem::replace(
        &mut runtime.events,
        tokio::sync::mpsc::unbounded_channel().1,
    );
    let geometry = SaveQueue::start(runtime._runtime.handle(), Arc::new(|_| Ok(())));
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_terminal_view::view::bind_keys(cx);
    });
    cx.add_window_view(|_, cx| {
        // This fixture inspects every running PTY before selecting another card.
        let config = tterm_core::config::AppConfig {
            startup_session_restore_mode: "all".into(),
            ..Default::default()
        };
        make_startup_window_with_config(runtime, events, workspace, geometry, command, config, cx)
    })
}

/// Every restored tab and its live session, in workspace order.
fn restored_sessions(
    view: &Entity<Prototype>,
    cx: &mut gpui_kit::App,
) -> Vec<(String, Arc<Session>)> {
    let workspace = view.read(cx);
    assert_eq!(workspace.tabs.len(), TABS.len());
    workspace
        .tabs
        .ordered()
        .map(|(_, tab)| {
            let session = tab
                .binding
                .as_ref()
                .and_then(|binding| binding.session())
                .unwrap_or_else(|| panic!("{} has no session", tab.saved_id()));
            assert!(session.is_live(), "{} did not start", tab.saved_id());
            (tab.saved_id().to_owned(), session)
        })
        .collect()
}

fn session_of<'a>(sessions: &'a [(String, Arc<Session>)], id: &str) -> &'a Session {
    &sessions
        .iter()
        .find(|(saved, _)| saved == id)
        .unwrap_or_else(|| panic!("{id} was not restored"))
        .1
}

/// Checks each tab shows its own snapshot, with its history, colors and
/// banner, and that the hostile snapshot leaves no visible side effect.
fn assert_restored(sessions: &[(String, Arc<Session>)]) {
    for (id, session) in sessions {
        let text = retained(&session.model());
        match id.as_str() {
            "legacy-one" => {
                assert!(text.contains("scrolled-off-0"), "missing scrolled-off line");
                assert!(text.contains("red 中文"), "missing SGR text");
                assert!(text.contains("$ cargo test"), "missing command line");
                assert!(
                    text.contains("Restored"),
                    "missing restore banner; retained={text:?}"
                );
                assert!(!text.contains("second-tab-only"));
                assert!(!text.contains("hostile-visible"));
                let model = session.model();
                assert_fixture_red_row_keeps_its_color(&model, &text);
            }
            "legacy-two" => {
                assert!(text.contains("second-tab-only"), "missing its own line");
                assert!(text.contains("scrolled-off-0"), "missing shared history");
                assert!(text.contains("Restored"), "missing restore banner");
                assert!(!text.contains("hostile-visible"));
            }
            "legacy-three" => {
                assert!(text.contains("hostile-visible"), "missing visible text");
                assert!(text.contains("SNAPSHOT-LINK"), "missing literal text");
                assert!(text.contains("Restored"), "missing restore banner");
                assert!(text.find("hostile-visible").unwrap() < text.find("Restored").unwrap());
                for leaked in [
                    "SNAPSHOT-TITLE",
                    "SNAPCLIP",
                    "SNAPSHOT-NOTIFY",
                    "SNAPSHOT-COMMAND",
                ] {
                    assert!(!text.contains(leaked), "{leaked} was drawn");
                }
                assert!(
                    session.clipboard_writes().take().is_none(),
                    "the snapshot wrote the clipboard"
                );
                assert_ne!(
                    session.title().lock().unwrap().as_deref(),
                    Some("SNAPSHOT-TITLE"),
                    "the snapshot changed the title"
                );
                let model = session.model();
                let link_line = text
                    .lines()
                    .position(|line| line.contains("SNAPSHOT-LINK"))
                    .unwrap();
                model.scroll_to_retained_line(link_line as i64);
                let snapshot = model.snapshot();
                model.scroll(Scroll::Bottom);
                assert!(
                    snapshot
                        .rows()
                        .iter()
                        .flat_map(|row| row.cells())
                        .all(|cell| cell.hyperlink.is_none()),
                    "the snapshot created a hyperlink"
                );
            }
            _ => {
                assert!(!text.contains("Restored"), "{id} showed a banner");
                assert!(!text.contains("scrolled-off-0"), "{id} showed history");
                assert!(!text.contains("hostile-visible"), "{id} showed history");
            }
        }
    }
}

/// Types into the new session and proves its output lands below the banner
/// without the history being replayed into the shell.
fn assert_new_output_follows(visual: &mut VisualTestContext, session: &Session) -> &'static str {
    let (probe, marker) = if cfg!(windows) {
        ("echo PROBE-%OS%\r\n", "PROBE-Windows_NT")
    } else {
        ("printf 'PROBE-%s\\n' FRESH\r\n", "PROBE-FRESH")
    };
    session.write_input(probe.as_bytes()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    let text = loop {
        visual.run_until_parked();
        let text = retained(&session.model());
        if text.contains(marker) {
            break text;
        }
        assert!(Instant::now() < deadline, "output: {text}");
        std::thread::sleep(Duration::from_millis(20));
    };
    let banner = text.find("Restored").unwrap();
    assert!(
        text.find("scrolled-off-0").unwrap() < banner,
        "history must come before the banner"
    );
    assert!(
        banner < text.find(marker).unwrap(),
        "new output must come last"
    );
    assert_eq!(
        text.matches("scrolled-off-0").count(),
        1,
        "the history was replayed into the PTY"
    );
    marker
}

#[gpui_kit::test]
fn legacy_snapshot_startup(cx: &mut TestAppContext) {
    const TEST: &str =
        "app::window::session::session_workspace::tests::legacy::legacy_snapshot_startup";
    let Some(root) = isolated_root(TEST) else {
        return;
    };
    let mut runtime = test_runtime();
    let config = init_root(&runtime, &root);
    let dir = seed(&config);
    let before = contents(&dir);
    let handle = runtime._runtime.handle().clone();
    let shell = CommandSpec::from_args(&[]).unwrap();
    let workspace = super::super::startup(&handle, shell.uses_saved_workspace(), true);
    assert_eq!(sorted_ids(&workspace), RESTORED);
    let persistence = workspace.persistence.clone();
    let (view, visual) = open_startup(cx, &mut runtime, workspace, shell);
    let sessions = visual.update(|_, cx| restored_sessions(&view, cx));
    assert_restored(&sessions);
    let marker = assert_new_output_follows(visual, session_of(&sessions, "legacy-one"));
    visual.update(|_, cx| view.read(cx).publish_workspace(cx));
    handle.block_on(persistence.flush_latest()).unwrap();

    let after = contents(&dir);
    for name in before.keys() {
        assert!(
            after.contains_key(name),
            "{} was pruned",
            name.to_string_lossy()
        );
    }
    let unowned = OsString::from("not-open.gz");
    assert_eq!(
        after.get(&unowned),
        before.get(&unowned),
        "an unowned snapshot changed"
    );
    let unowned =
        read_legacy_snapshot(&dir, "not-open").expect("the unowned Tauri snapshot stays readable");
    assert_eq!(unowned.content, "unowned Tauri history\n");
    let restored = read_legacy_snapshot(&dir, "legacy-one")
        .expect("the GPUI snapshot is readable through the old reader");
    assert!(
        restored.content.contains(marker),
        "the saved content is stale: {:?}",
        restored.content
    );
    visual.update(|window, _| window.remove_window());
}

/// Closing saves the live ANSI content, colors included, and the next launch
/// must replay that file with every line still in its original column.
#[gpui_kit::test]
fn close_save_reopen_restores_indented_snapshot_layout(cx: &mut TestAppContext) {
    const TEST: &str = "app::window::session::session_workspace::tests::legacy::close_save_reopen_restores_indented_snapshot_layout";
    let Some(root) = isolated_root(TEST) else {
        return;
    };
    let mut runtime = test_runtime();
    let config = init_root(&runtime, &root);
    let dir = seed_indented(&config);
    let handle = runtime._runtime.handle().clone();
    let shell = CommandSpec::from_args(&[]).unwrap();

    let marker;
    let expected_plain;
    {
        let workspace = super::super::startup(&handle, shell.uses_saved_workspace(), true);
        assert_eq!(sorted_ids(&workspace), ["indented-one"]);
        let (view, visual) = open_startup(cx, &mut runtime, workspace, shell.clone());
        let session = visual.update(|_, cx| restored_session(&view, "indented-one", cx));
        assert_indented_layout(&session.model().buffer_text());

        // A row the new session printed after reactivating must reach the
        // close save too, so the reopen check covers live output.
        marker = assert_new_output_follows(visual, &session);
        // Captured before the close so the reopen can compare the exact
        // logical text instead of guessing how the ANSI file encodes it.
        expected_plain = session.model().buffer_text();
        visual.update(|window, cx| {
            view.update(cx, |workspace, cx| {
                assert!(!workspace.begin_close(window, cx));
            });
        });
        super::wait_for_window_close(visual);
    }

    let saved = read_legacy_snapshot(&dir, "indented-one").expect("the close writes a snapshot");
    assert!(
        !has_bare_linefeed(&saved.content),
        "new snapshots must separate logical lines with CRLF: {:?}",
        saved.content
    );

    {
        let workspace = super::super::startup(&handle, shell.uses_saved_workspace(), true);
        assert_eq!(sorted_ids(&workspace), ["indented-one"]);
        let (view, visual) = open_startup(cx, &mut runtime, workspace, shell);
        let session = visual.update(|_, cx| restored_session(&view, "indented-one", cx));
        let model = session.model();
        let text = model.buffer_text();
        assert!(
            text.contains(&expected_plain),
            "the reopened layout differs from the live text: {text:?}"
        );
        assert_indented_layout(&text);
        assert!(
            text.lines().any(|line| line == marker),
            "the saved live output was lost: {text:?}"
        );
        // The fixture's colored row must come back styled, not as plain text.
        assert_fixture_red_row_keeps_its_color(&model, &retained(&model));
        visual.update(|window, _| window.remove_window());
    }
}

/// An explicit `--exec` or `--ssh` run, the turned-off setting and a missing
/// folder all skip the snapshots; only an ordinary launch with the setting on
/// reads them, and nothing in the folder is pruned.
#[gpui_kit::test]
fn legacy_snapshot_bypasses_explicit_launch_and_disabled_setting(_cx: &mut TestAppContext) {
    const TEST: &str = "app::window::session::session_workspace::tests::legacy::legacy_snapshot_bypasses_explicit_launch_and_disabled_setting";
    let Some(root) = isolated_root(TEST) else {
        return;
    };
    let runtime = test_runtime();
    let config = init_root(&runtime, &root);
    let dir = seed(&config);
    let before = contents(&dir);
    let handle = runtime._runtime.handle();

    let exec = CommandSpec::from_args(&["--exec".into(), "echo".into()]).unwrap();
    assert!(!exec.uses_saved_workspace());
    let explicit = super::super::startup(handle, exec.uses_saved_workspace(), true);
    assert!(!explicit.restore);
    assert!(explicit.legacy.is_empty());

    let ssh = CommandSpec::from_args(&["--ssh".into(), "prod".into()]).unwrap();
    assert!(!ssh.uses_saved_workspace());
    let remote = super::super::startup(handle, ssh.uses_saved_workspace(), true);
    assert!(!remote.restore);
    assert!(remote.legacy.is_empty());

    let disabled = super::super::startup(handle, true, false);
    assert!(disabled.restore);
    assert!(disabled.legacy.is_empty());

    let enabled = super::super::startup(handle, true, true);
    assert!(enabled.restore);
    assert_eq!(sorted_ids(&enabled), RESTORED);
    assert_eq!(contents(&dir), before);

    fs::remove_dir_all(&dir).unwrap();
    let missing = super::super::startup(handle, true, true);
    assert!(missing.restore);
    assert!(missing.legacy.is_empty());
}
