use super::*;
use crate::terminal_demo::session::Session;

struct OpenedSyntheticServer {
    session: Arc<Session>,
    server: ShellServer,
}

fn open_synthetic_server(harness: &mut Harness<'_>, id: &str) -> OpenedSyntheticServer {
    let server = ShellServer::start(harness._runtime._runtime.handle());
    trust_server(id, id, &server);
    let launch = direct_launch(id, id, &server);
    let root = harness.root.clone();
    let session = harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            let id = workspace
                .open_saved_profile_launch(launch, window, cx)
                .unwrap();
            workspace
                .tabs
                .get(id)
                .unwrap()
                .binding
                .as_ref()
                .unwrap()
                .session()
                .unwrap()
        })
    });
    pump_until(harness.visual, "saved server ready", |_| {
        output(&session.model()).contains("SAVED_SSH_READY")
    });
    OpenedSyntheticServer { session, server }
}

#[gpui_kit::test]
fn submit_command_targets_one_generation_and_encodes_once(cx: &mut TestAppContext) {
    const TARGET_EXPECTED: &[u8] = b"hello\r\x1b[200~one\rtwo\x1b[201~\ra\rb\r";
    const OTHER_EXPECTED: &[u8] = b"peer\r";
    let mut harness = harness(cx);
    let target = open_synthetic_server(&mut harness, "composer-target");
    let other = open_synthetic_server(&mut harness, "composer-peer");
    target.session.model().write(b"\x1b[?2004h");
    target.session.submit_command("hello\n\n").unwrap();
    target.session.submit_command("one\r\ntwo").unwrap();
    target.session.model().write(b"\x1b[?2004l");
    target.session.submit_command("a\nb").unwrap();
    other.session.submit_command("peer").unwrap();
    pump_until(harness.visual, "command transcripts", |_| {
        target.server.inputs().len() >= TARGET_EXPECTED.len()
            && other.server.inputs().len() >= OTHER_EXPECTED.len()
    });
    assert_eq!(target.server.inputs().as_slice(), TARGET_EXPECTED);
    assert_eq!(other.server.inputs().as_slice(), OTHER_EXPECTED);
    harness.visual.update(|window, _| window.remove_window());
}
